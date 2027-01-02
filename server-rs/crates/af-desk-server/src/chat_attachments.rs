use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use af_desk_db::DeskDb;
use af_desk_db::write::new_uuid;
use af_desk_db::write_sessions::RegisterArtifactParams;
use http::StatusCode;
use serde::{Deserialize, Serialize};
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
    pub image_number: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl AttachmentError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }
}

const REFERENCE_DATA_OPEN: &str = "<untrusted_reference_data";
const REFERENCE_DATA_CLOSE: &str = "</untrusted_reference_data>";

fn strip_untrusted_reference_data(lower: &str) -> String {
    let mut out = String::with_capacity(lower.len());
    let mut rest = lower;
    while let Some(start) = rest.find(REFERENCE_DATA_OPEN) {
        out.push_str(&rest[..start]);
        match rest[start..].find(REFERENCE_DATA_CLOSE) {
            Some(end) => rest = &rest[start + end + REFERENCE_DATA_CLOSE.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

pub fn prompt_contains_http_url(text: &str) -> bool {
    let lower = strip_untrusted_reference_data(&text.to_ascii_lowercase());
    lower.contains("https://") || lower.contains("http://")
}

fn format_attachment_line(att: &SavedChatAttachment) -> String {
    match att.image_number {
        Some(num) => format!(
            "- [Image #{num}] {} ({}, {} bytes): {}",
            att.name,
            att.mime_type,
            att.size_bytes,
            att.path.display()
        ),
        None => format!(
            "- {} ({}, {} bytes): {}",
            att.name,
            att.mime_type,
            att.size_bytes,
            att.path.display()
        ),
    }
}

pub fn format_attachments_prompt_block(attachments: &[SavedChatAttachment]) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(attachments.len() + 1);
    lines.push("[Attached files]".to_string());
    for att in attachments {
        lines.push(format_attachment_line(att));
    }
    Some(lines.join("\n"))
}

fn is_managed_attachment_block_line(in_block: &mut bool, line: &str) -> bool {
    if line == "[Attached files]" {
        *in_block = true;
        return false;
    }
    if *in_block {
        if line.starts_with("- ") {
            return true;
        }
        *in_block = false;
    }
    false
}

fn line_matches_attachment_path(line: &str, path_suffix: &str) -> bool {
    line.starts_with("- ") && line.ends_with(path_suffix)
}

fn update_prompt_managed_attachment_lines(
    prompt: &str,
    attachments: &[SavedChatAttachment],
) -> (String, Vec<bool>) {
    let mut handled = vec![false; attachments.len()];
    let mut in_block = false;
    let mut changed = false;
    let mut lines: Vec<String> = Vec::new();
    for line in prompt.lines() {
        if is_managed_attachment_block_line(&mut in_block, line) {
            let mut replaced = None;
            for (idx, att) in attachments.iter().enumerate() {
                if handled[idx] {
                    continue;
                }
                let exact = format_attachment_line(att);
                if line == exact {
                    handled[idx] = true;
                    break;
                }
                let suffix = format!(": {}", att.path.display());
                if line_matches_attachment_path(line, &suffix) {
                    if att.image_number.is_some() || line.starts_with("- [Image #") {
                        replaced = Some(exact);
                        handled[idx] = true;
                        changed = true;
                        break;
                    }
                    handled[idx] = true;
                    break;
                }
            }
            lines.push(replaced.unwrap_or_else(|| line.to_string()));
        } else {
            lines.push(line.to_string());
        }
    }
    if changed {
        let mut rebuilt = lines.join("\n");
        if prompt.ends_with('\n') {
            rebuilt.push('\n');
        }
        (rebuilt, handled)
    } else {
        (prompt.to_string(), handled)
    }
}

fn handoff_managed_block_has_attachment(handoff_context: &str, att: &SavedChatAttachment) -> bool {
    let exact_line = format_attachment_line(att);
    let path_suffix = format!(": {}", att.path.display());
    let mut in_block = false;
    for line in handoff_context.lines() {
        if !is_managed_attachment_block_line(&mut in_block, line) {
            continue;
        }
        if line == exact_line {
            return true;
        }
        if att.image_number.is_none() && line_matches_attachment_path(line, &path_suffix) {
            return true;
        }
    }
    false
}

pub fn append_attachments_prompt_block(
    prompt: &str,
    handoff_context: Option<&str>,
    attachments: &[SavedChatAttachment],
) -> String {
    if attachments.is_empty() {
        return prompt.to_string();
    }
    let (updated_prompt, handled_in_prompt) =
        update_prompt_managed_attachment_lines(prompt, attachments);
    let missing: Vec<SavedChatAttachment> = attachments
        .iter()
        .enumerate()
        .filter(|(idx, att)| {
            if handled_in_prompt[*idx] {
                return false;
            }
            !handoff_context.is_some_and(|ctx| handoff_managed_block_has_attachment(ctx, att))
        })
        .map(|(_, att)| att.clone())
        .collect();
    if missing.is_empty() {
        return updated_prompt;
    }
    match format_attachments_prompt_block(&missing) {
        Some(block) if updated_prompt.trim().is_empty() => block,
        Some(block) => format!("{updated_prompt}\n\n{block}"),
        None => updated_prompt,
    }
}

pub fn ordered_images_for_provider(
    attachments: &[SavedChatAttachment],
) -> Vec<&SavedChatAttachment> {
    let mut numbered: Vec<&SavedChatAttachment> = attachments
        .iter()
        .filter(|att| att.is_image && att.image_number.is_some())
        .collect();
    numbered.sort_by_key(|att| att.image_number.unwrap_or(u32::MAX));
    numbered.extend(
        attachments
            .iter()
            .filter(|att| att.is_image && att.image_number.is_none()),
    );
    numbered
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

fn session_attachments_segments(raw: &str) -> Option<(&'static str, String)> {
    if raw.is_empty() {
        return None;
    }
    Some((
        "sessions-v2",
        af_desk_db::write::sha256_lower_hex(raw.as_bytes()),
    ))
}

fn attachments_dir_if_exists_segments_raw(data_dir: &Path, segments: &[&str]) -> Option<PathBuf> {
    let canon_data = fs::canonicalize(data_dir).ok()?;
    let mut candidate = canon_data.join("chat-attachments");
    for seg in segments {
        if !is_single_safe_component(seg) {
            return None;
        }
        candidate.push(seg);
    }
    check_attachment_directory(&canon_data, &candidate, false).ok()?;
    let meta = fs::symlink_metadata(&candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return None;
    }
    let canon_target = fs::canonicalize(&candidate).ok()?;
    (canon_target == candidate).then_some(canon_target)
}

fn attachments_dir_if_exists_segments(data_dir: &Path, segments: &[&str]) -> Option<PathBuf> {
    let encoded: Vec<String> = segments
        .iter()
        .map(|seg| sanitize_path_segment(seg, "default"))
        .collect();
    let refs: Vec<&str> = encoded.iter().map(String::as_str).collect();
    attachments_dir_if_exists_segments_raw(data_dir, &refs)
}

pub fn session_attachments_dir_if_exists(data_dir: &Path, session_id: &str) -> Option<PathBuf> {
    let (scope_dir, safe_session_id) = session_attachments_segments(session_id)?;
    attachments_dir_if_exists_segments_raw(data_dir, &[scope_dir, &safe_session_id])
}

pub fn ensure_session_attachments_dir(data_dir: &Path, session_id: &str) -> Option<PathBuf> {
    let (scope_dir, safe_session_id) = session_attachments_segments(session_id)?;
    fs::create_dir_all(data_dir).ok()?;
    let canon_data = fs::canonicalize(data_dir).ok()?;
    let candidate = canon_data
        .join("chat-attachments")
        .join(scope_dir)
        .join(safe_session_id);
    check_attachment_directory(&canon_data, &candidate, true).ok()?;
    let canon_target = fs::canonicalize(&candidate).ok()?;
    (canon_target == candidate).then_some(canon_target)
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
        image_number: Option<u32>,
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

pub fn infer_text_ext_from_name(raw_name: &str) -> Option<&'static str> {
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
            image_number: None,
            bytes,
        });
    }

    if !has_upload {
        return Ok(None);
    }

    let mut next_image_number: u32 = 0;
    for item in &mut prepared {
        if let PreparedAttachment::Upload {
            verified_mime,
            image_number,
            ..
        } = item
            && is_vision_safe_image_mime(verified_mime)
        {
            next_image_number = next_image_number.saturating_add(1);
            *image_number = Some(next_image_number);
        }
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
                ..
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

fn strip_client_image_number(item: &mut Value) {
    if let Some(obj) = item.as_object_mut() {
        obj.remove("imageNumber");
    }
}

fn strip_client_image_numbers_in_body(body: &mut Value) {
    if let Some(items) = body.get_mut("attachments").and_then(Value::as_array_mut) {
        for item in items {
            strip_client_image_number(item);
        }
    }
    if let Some(items) = body
        .get_mut("input")
        .and_then(|v| v.get_mut("attachments"))
        .and_then(Value::as_array_mut)
    {
        for item in items {
            strip_client_image_number(item);
        }
    }
}

fn sanitized_attachment_json(att: &SavedChatAttachment, sha256: Option<&str>) -> Value {
    let kind = if att.is_image { "image" } else { "file" };
    let mut val = json!({
        "id": att.id,
        "type": kind,
        "kind": kind,
        "name": att.name,
        "mimeType": att.mime_type,
        "mediaType": att.mime_type,
        "sizeBytes": att.size_bytes,
        "path": att.path.to_string_lossy(),
        "imageNumber": att.image_number,
        "source": {
            "type": "artifact",
            "artifactId": att.id,
        }
    });
    if let Some(sha) = sha256
        && let Some(obj) = val.as_object_mut()
    {
        obj.insert("sha256".to_string(), json!(sha));
    }
    val
}

#[cfg(test)]
fn ingest_chat_attachments(
    data_dir: &Path,
    scope_kind: &str,
    scope_id: &str,
    body: &Value,
) -> Result<(Value, Vec<SavedChatAttachment>), AttachmentError> {
    let safe_scope_kind = sanitize_path_segment(scope_kind, "chat");
    if safe_scope_kind == "sessions" || safe_scope_kind == "sessions-v2" {
        let (scope_dir, safe_scope_id) =
            session_attachments_segments(scope_id).ok_or_else(|| {
                AttachmentError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_session_id",
                    "Session ID is required",
                )
            })?;
        return ingest_chat_attachments_segments(data_dir, &[scope_dir, &safe_scope_id], body);
    }
    let safe_scope_id = sanitize_path_segment(scope_id, "default");
    ingest_chat_attachments_segments(data_dir, &[&safe_scope_kind, &safe_scope_id], body)
}

const BOT_STAGING_ROOT: &str = ".bot-upload-staging";
const BOT_QUARANTINE_DIR: &str = "quarantine";
const BOT_LEGACY_PENDING: &str = ".bot-upload-pending";
const STAGED_MANIFEST_NAME: &str = "manifest.json";
const RESTORE_CHECKPOINT_NAME: &str = ".restore-checkpoint.json";

#[derive(Debug, Clone)]
struct BotUploadScope {
    bot_id: String,
    conversation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagedUploadEntry {
    artifact_id: String,
    bot_id: String,
    conversation_id: String,
    file_name: String,
    rel_path: String,
    staged_name: String,
    size_bytes: u64,
    sha256: String,
    #[serde(default)]
    dev: Option<u64>,
    #[serde(default)]
    ino: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagedRequestManifest {
    version: u32,
    request_id: String,
    entries: Vec<StagedUploadEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct QuarantineManifest {
    version: u32,
    bot_id: String,
    conversation_id: String,
    file_name: String,
    #[serde(default)]
    artifact_id: Option<String>,
    #[serde(default)]
    expected_size: Option<u64>,
    #[serde(default)]
    expected_sha256: Option<String>,
    #[serde(default)]
    expected_dev: Option<u64>,
    #[serde(default)]
    expected_ino: Option<u64>,
    payload_name: String,
    #[serde(default)]
    restore_dir_dev: Option<u64>,
    #[serde(default)]
    restore_dir_ino: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RestoreDirCheckpoint {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
fn file_dev_ino(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}

fn write_private_new_file(path: &Path, bytes: &[u8]) -> std::io::Result<fs::Metadata> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    file.metadata()
}

fn write_json_atomic<T: Serialize>(dir: &Path, file_name: &str, value: &T) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(value)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let tmp_path = dir.join(format!("{file_name}.tmp-{}", new_uuid()));
    let final_path = dir.join(file_name);
    if let Err(err) = write_private_new_file(&tmp_path, &bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn is_single_safe_component(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

fn validate_bot_dest_parts(bot_id: &str, conv_id: &str, file_name: &str) -> bool {
    !bot_id.is_empty()
        && !conv_id.is_empty()
        && sanitize_path_segment(bot_id, "") == bot_id
        && sanitize_path_segment(conv_id, "") == conv_id
        && is_single_safe_component(file_name)
}

fn validate_staged_entry(entry: &StagedUploadEntry) -> bool {
    if !validate_bot_dest_parts(&entry.bot_id, &entry.conversation_id, &entry.file_name)
        || !is_single_safe_component(&entry.staged_name)
        || entry.staged_name == STAGED_MANIFEST_NAME
    {
        return false;
    }
    if uuid::Uuid::parse_str(&entry.artifact_id).is_err() {
        return false;
    }
    let prefix = format!("{}-", entry.artifact_id);
    if !entry.file_name.starts_with(&prefix) {
        return false;
    }
    let expected_rel = format!(
        "chat-attachments/bots/{}/{}/{}",
        entry.bot_id, entry.conversation_id, entry.file_name
    );
    entry.rel_path == expected_rel && entry.sha256.len() == 64
}

fn open_regular_file_nofollow(path: &Path) -> std::io::Result<(fs::File, fs::Metadata)> {
    let link_meta = fs::symlink_metadata(path)?;
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "path is not a regular file",
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "opened handle is not a regular file",
        ));
    }
    #[cfg(unix)]
    if file_dev_ino(&meta) != file_dev_ino(&link_meta) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "file identity changed during open",
        ));
    }
    Ok((file, meta))
}

fn read_regular_file_checked(path: &Path) -> std::io::Result<Vec<u8>> {
    let (mut file, _) = open_regular_file_nofollow(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn sha256_hex_reader(reader: &mut impl Read) -> std::io::Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok((total, out))
}

fn remove_tmp_files_in_dir(dir: &Path) -> std::io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(iter) => iter,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.contains(".tmp-") {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err),
        };
        if !meta.file_type().is_symlink() && meta.file_type().is_file() {
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

fn ensure_private_staging_root(data_dir: &Path) -> std::io::Result<PathBuf> {
    let staging_root = data_dir.join(BOT_STAGING_ROOT);
    match create_private_dir(&staging_root) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    check_attachment_directory(data_dir, &staging_root, false)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message))?;
    set_attachment_dir_mode(&staging_root);
    Ok(staging_root)
}

fn verify_regular_file_identity(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
    expected_dev: Option<u64>,
    expected_ino: Option<u64>,
) -> std::io::Result<fs::Metadata> {
    let (mut file, meta) = open_regular_file_nofollow(path)?;
    #[cfg(unix)]
    if let (Some(dev), Some(ino)) = (expected_dev, expected_ino)
        && file_dev_ino(&meta) != (dev, ino)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "staged attachment identity changed",
        ));
    }
    #[cfg(not(unix))]
    let _ = (expected_dev, expected_ino);
    if meta.len() != expected_size {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "staged attachment size mismatch",
        ));
    }
    let (read_len, actual_sha) = sha256_hex_reader(&mut file)?;
    if read_len != expected_size || actual_sha != expected_sha256 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "staged attachment digest mismatch",
        ));
    }
    Ok(meta)
}

fn is_same_regular_file_checked(
    reference_meta: &fs::Metadata,
    candidate_path: &Path,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
    require_explicit_identity: bool,
) -> std::io::Result<bool> {
    if require_explicit_identity && (expected_size.is_none() || expected_sha256.is_none()) {
        return Ok(false);
    }
    let (mut file, meta) = match open_regular_file_nofollow(candidate_path) {
        Ok(pair) => pair,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) if err.kind() == std::io::ErrorKind::InvalidData => return Ok(false),
        Err(err) => return Err(err),
    };
    #[cfg(unix)]
    if !require_explicit_identity && file_dev_ino(reference_meta) != file_dev_ino(&meta) {
        return Ok(false);
    }
    #[cfg(not(unix))]
    let _ = reference_meta;
    if let Some(size) = expected_size
        && meta.len() != size
    {
        return Ok(false);
    }
    if let Some(sha) = expected_sha256 {
        let (read_len, actual_sha) = sha256_hex_reader(&mut file)?;
        if expected_size.is_some_and(|size| read_len != size) || actual_sha != sha {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_same_regular_file(
    reference_meta: &fs::Metadata,
    candidate_path: &Path,
    expected_size: Option<u64>,
    expected_sha256: Option<&str>,
) -> std::io::Result<bool> {
    is_same_regular_file_checked(
        reference_meta,
        candidate_path,
        expected_size,
        expected_sha256,
        cfg!(not(unix)),
    )
}

fn publish_verified_staged_file(
    data_dir: &Path,
    staged_path: &Path,
    entry: &StagedUploadEntry,
) -> std::io::Result<()> {
    let dest_dir = data_dir
        .join("chat-attachments/bots")
        .join(&entry.bot_id)
        .join(&entry.conversation_id);
    check_attachment_directory(data_dir, &dest_dir, true)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message))?;
    let staged_meta = verify_regular_file_identity(
        staged_path,
        entry.size_bytes,
        &entry.sha256,
        entry.dev,
        entry.ino,
    )?;
    let dest_path = dest_dir.join(&entry.file_name);
    match fs::symlink_metadata(&dest_path) {
        Ok(_) => {
            if is_same_regular_file(
                &staged_meta,
                &dest_path,
                Some(entry.size_bytes),
                Some(&entry.sha256),
            )? {
                return Ok(());
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "destination path already occupied",
            ));
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    match fs::hard_link(staged_path, &dest_path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if is_same_regular_file(
                &staged_meta,
                &dest_path,
                Some(entry.size_bytes),
                Some(&entry.sha256),
            )? {
                Ok(())
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

fn remove_staged_request_dir(req_dir: &Path) -> std::io::Result<()> {
    let meta = match fs::symlink_metadata(req_dir) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "staging request entry is not a directory",
        ));
    }
    for entry in fs::read_dir(req_dir)? {
        let entry = entry?;
        let path = entry.path();
        let child_meta = fs::symlink_metadata(&path)?;
        if child_meta.file_type().is_symlink() || !child_meta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unexpected non-file entry inside staging request directory",
            ));
        }
        fs::remove_file(&path)?;
    }
    fs::remove_dir(req_dir)
}

fn restore_regular_file_lossless(src: &Path, dest: &Path) -> std::io::Result<()> {
    let src_meta = fs::symlink_metadata(src)?;
    match fs::hard_link(src, dest) {
        Ok(()) => fs::remove_file(src),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            if is_same_regular_file(&src_meta, dest, None, None)? {
                fs::remove_file(src)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(unix)]
fn restore_symlink_lossless(src: &Path, dest: &Path) -> std::io::Result<()> {
    let target = fs::read_link(src)?;
    match std::os::unix::fs::symlink(&target, dest) {
        Ok(()) => fs::remove_file(src),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let dest_meta = fs::symlink_metadata(dest)?;
            if dest_meta.file_type().is_symlink()
                && fs::read_link(dest)?.as_os_str() == target.as_os_str()
            {
                fs::remove_file(src)
            } else {
                Err(err)
            }
        }
        Err(err) => Err(err),
    }
}

#[cfg(not(unix))]
fn restore_symlink_lossless(_src: &Path, _dest: &Path) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "symlink restoration is unsupported on this platform",
    ))
}

#[cfg(unix)]
fn ensure_owner_writable_dir(path: &Path, meta: &fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = meta.permissions().mode();
    if mode & 0o700 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o700))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn ensure_owner_writable_dir(_path: &Path, _meta: &fs::Metadata) -> std::io::Result<()> {
    Ok(())
}

fn restore_dir_children_lossless(
    src_dir: &Path,
    dest_dir: &Path,
    resuming_owned_tree: bool,
) -> std::io::Result<()> {
    let src_meta = fs::symlink_metadata(src_dir)?;
    ensure_owner_writable_dir(src_dir, &src_meta)?;
    for entry in fs::read_dir(src_dir)? {
        let entry = entry?;
        let child_src = entry.path();
        let child_dest = dest_dir.join(entry.file_name());
        let child_meta = fs::symlink_metadata(&child_src)?;
        let ft = child_meta.file_type();
        if ft.is_symlink() {
            restore_symlink_lossless(&child_src, &child_dest)?;
        } else if ft.is_file() {
            restore_regular_file_lossless(&child_src, &child_dest)?;
        } else if ft.is_dir() {
            let orig_perms = child_meta.permissions();
            match create_private_dir(&child_dest) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if resuming_owned_tree {
                        let existing_meta = fs::symlink_metadata(&child_dest)?;
                        if existing_meta.file_type().is_symlink()
                            || !existing_meta.file_type().is_dir()
                        {
                            return Err(err);
                        }
                    } else {
                        return Err(err);
                    }
                }
                Err(err) => return Err(err),
            }
            restore_dir_children_lossless(&child_src, &child_dest, resuming_owned_tree)?;
            let _ = fs::set_permissions(&child_dest, orig_perms);
            fs::remove_dir(&child_src)?;
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "unsupported special file type during restoration",
            ));
        }
    }
    Ok(())
}

fn restore_quarantined_object_lossless(
    data_dir: &Path,
    dest_dir: &Path,
    dest: &Path,
    src: &Path,
    resume_dir: Option<(u64, u64)>,
    mut record_dir_checkpoint: impl FnMut(u64, u64) -> std::io::Result<()>,
) -> std::io::Result<()> {
    check_attachment_directory(data_dir, dest_dir, true)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message))?;
    let src_meta = fs::symlink_metadata(src)?;
    let ft = src_meta.file_type();
    if ft.is_symlink() {
        return restore_symlink_lossless(src, dest);
    }
    if ft.is_file() {
        return restore_regular_file_lossless(src, dest);
    }
    if ft.is_dir() {
        let orig_perms = src_meta.permissions();
        let resuming = match create_private_dir(dest) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    let checkpoint_res: std::io::Result<()> = (|| {
                        let dest_meta = fs::symlink_metadata(dest)?;
                        let (dev, ino) = file_dev_ino(&dest_meta);
                        record_dir_checkpoint(dev, ino)
                    })();
                    if let Err(err) = checkpoint_res {
                        let _ = fs::remove_dir(dest);
                        return Err(err);
                    }
                }
                #[cfg(not(unix))]
                let _ = &mut record_dir_checkpoint;
                false
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                #[cfg(unix)]
                {
                    let dest_meta = fs::symlink_metadata(dest)?;
                    let matches_checkpoint = !dest_meta.file_type().is_symlink()
                        && dest_meta.file_type().is_dir()
                        && resume_dir == Some(file_dev_ino(&dest_meta));
                    if !matches_checkpoint {
                        return Err(err);
                    }
                    true
                }
                #[cfg(not(unix))]
                {
                    let _ = resume_dir;
                    return Err(err);
                }
            }
            Err(err) => return Err(err),
        };
        restore_dir_children_lossless(src, dest, resuming)?;
        let _ = fs::set_permissions(dest, orig_perms);
        return fs::remove_dir(src);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unsupported quarantined object type",
    ))
}

fn is_artifact_committed(
    tx: &af_desk_db::rusqlite::Connection,
    artifact_id: &str,
    rel_path: &str,
) -> Result<bool, af_desk_db::DbError> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM artifacts WHERE id = ?1 AND path = ?2)",
        [artifact_id, rel_path],
        |row| row.get(0),
    )?)
}

fn log_deferred_recovery(context: &str, err: &std::io::Error) {
    eprintln!(
        "Bot attachment recovery ({context}) deferred until next boot: {}",
        err.kind()
    );
}

fn recover_staged_request_dir(
    tx: &af_desk_db::rusqlite::Connection,
    root: &Path,
    req_dir: &Path,
) -> Result<(), af_desk_db::DbError> {
    let dir_meta = fs::symlink_metadata(req_dir)?;
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "staging entry is not a directory",
        )
        .into());
    }
    let manifest_path = req_dir.join(STAGED_MANIFEST_NAME);
    let manifest_bytes = match read_regular_file_checked(&manifest_path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            remove_staged_request_dir(req_dir)?;
            return Ok(());
        }
        Err(err) => return Err(err.into()),
    };
    let manifest: StagedRequestManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    let mut all_resolved = true;
    for entry in &manifest.entries {
        if !validate_staged_entry(entry) {
            all_resolved = false;
            continue;
        }
        let committed = is_artifact_committed(tx, &entry.artifact_id, &entry.rel_path)?;
        let staged_path = req_dir.join(&entry.staged_name);
        if !committed {
            match fs::symlink_metadata(&staged_path) {
                Ok(meta) if !meta.file_type().is_symlink() && meta.file_type().is_file() => {
                    if let Err(err) = fs::remove_file(&staged_path) {
                        log_deferred_recovery("uncommitted-staged-remove", &err);
                        all_resolved = false;
                    }
                }
                Ok(_) => {
                    all_resolved = false;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    log_deferred_recovery("uncommitted-staged-stat", &err);
                    all_resolved = false;
                }
            }
            continue;
        }
        match fs::symlink_metadata(&staged_path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let dest_dir = root
                    .join("chat-attachments/bots")
                    .join(&entry.bot_id)
                    .join(&entry.conversation_id);
                let dest = dest_dir.join(&entry.file_name);
                if check_attachment_directory(root, &dest_dir, false).is_err()
                    || verify_regular_file_identity(
                        &dest,
                        entry.size_bytes,
                        &entry.sha256,
                        None,
                        None,
                    )
                    .is_err()
                {
                    all_resolved = false;
                }
            }
            Ok(_) => match publish_verified_staged_file(root, &staged_path, entry) {
                Ok(()) => {
                    if let Err(err) = fs::remove_file(&staged_path) {
                        log_deferred_recovery("committed-staged-cleanup", &err);
                        all_resolved = false;
                    }
                }
                Err(err) => {
                    log_deferred_recovery("committed-staged-publish", &err);
                    all_resolved = false;
                }
            },
            Err(err) => {
                log_deferred_recovery("committed-staged-stat", &err);
                all_resolved = false;
            }
        }
    }
    if all_resolved {
        remove_staged_request_dir(req_dir)?;
    }
    Ok(())
}

fn recover_quarantine_entry_dir(
    tx: &af_desk_db::rusqlite::Connection,
    root: &Path,
    entry_dir: &Path,
) -> Result<(), af_desk_db::DbError> {
    let dir_meta = fs::symlink_metadata(entry_dir)?;
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "quarantine entry is not a directory",
        )
        .into());
    }
    let manifest_path = entry_dir.join(STAGED_MANIFEST_NAME);
    let manifest_bytes = read_regular_file_checked(&manifest_path)?;
    let mut manifest: QuarantineManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    if !validate_bot_dest_parts(
        &manifest.bot_id,
        &manifest.conversation_id,
        &manifest.file_name,
    ) || !is_single_safe_component(&manifest.payload_name)
        || manifest.payload_name == STAGED_MANIFEST_NAME
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid quarantine manifest",
        )
        .into());
    }
    let dest_dir = root
        .join("chat-attachments/bots")
        .join(&manifest.bot_id)
        .join(&manifest.conversation_id);
    let dest = dest_dir.join(&manifest.file_name);
    let payload = entry_dir.join(&manifest.payload_name);
    let payload_exists = match fs::symlink_metadata(&payload) {
        Ok(_) => true,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
        Err(err) => return Err(err.into()),
    };
    if payload_exists {
        let rel_path = format!(
            "chat-attachments/bots/{}/{}/{}",
            manifest.bot_id, manifest.conversation_id, manifest.file_name
        );
        let discardable_own_uncommitted = if let (Some(aid), Some(size), Some(sha)) = (
            manifest.artifact_id.as_deref(),
            manifest.expected_size,
            manifest.expected_sha256.as_deref(),
        ) {
            !is_artifact_committed(tx, aid, &rel_path)?
                && verify_regular_file_identity(
                    &payload,
                    size,
                    sha,
                    manifest.expected_dev,
                    manifest.expected_ino,
                )
                .is_ok()
        } else {
            false
        };
        if discardable_own_uncommitted {
            fs::remove_file(&payload)?;
        } else {
            let resume_dir = manifest.restore_dir_dev.zip(manifest.restore_dir_ino);
            let mut checkpoint_manifest = manifest.clone();
            restore_quarantined_object_lossless(
                root,
                &dest_dir,
                &dest,
                &payload,
                resume_dir,
                |dev, ino| {
                    checkpoint_manifest.restore_dir_dev = Some(dev);
                    checkpoint_manifest.restore_dir_ino = Some(ino);
                    write_json_atomic(entry_dir, STAGED_MANIFEST_NAME, &checkpoint_manifest)
                },
            )?;
            manifest = checkpoint_manifest;
        }
    }
    let _ = manifest;
    fs::remove_file(&manifest_path)?;
    remove_tmp_files_in_dir(entry_dir)?;
    fs::remove_dir(entry_dir)?;
    Ok(())
}

fn recover_legacy_pending_dir(
    tx: &af_desk_db::rusqlite::Connection,
    root: &Path,
) -> Result<(), af_desk_db::DbError> {
    let legacy_dir = root.join(BOT_LEGACY_PENDING);
    if !legacy_dir.try_exists()? {
        return Ok(());
    }
    check_attachment_directory(root, &legacy_dir, false)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message))?;
    for entry in fs::read_dir(&legacy_dir)? {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                log_deferred_recovery("legacy-read-entry", &err);
                continue;
            }
        };
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(err) => {
                log_deferred_recovery("legacy-stat-entry", &err);
                continue;
            }
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let mut parts = name.splitn(3, '.');
        let (Some(bot), Some(conv), Some(file)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if !validate_bot_dest_parts(bot, conv, file)
            || file
                .get(..36)
                .is_none_or(|id| uuid::Uuid::parse_str(id).is_err())
            || file.as_bytes().get(36) != Some(&b'-')
        {
            continue;
        }
        let artifact_id = &file[..36];
        let dest_dir = root.join("chat-attachments/bots").join(bot).join(conv);
        let dest = dest_dir.join(file);
        let rel = format!("chat-attachments/bots/{bot}/{conv}/{file}");
        let committed = is_artifact_committed(tx, artifact_id, &rel)?;
        let scope = legacy_dir.join(format!(".retire-{artifact_id}"));
        let held = scope.join("file");
        let checkpoint_path = scope.join(RESTORE_CHECKPOINT_NAME);
        let step_result: std::io::Result<()> = (|| {
            let scope_exists = match fs::symlink_metadata(&scope) {
                Ok(scope_meta) => {
                    if scope_meta.file_type().is_symlink() || !scope_meta.file_type().is_dir() {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "legacy retire scope is not a directory",
                        ));
                    }
                    true
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => return Err(err),
            };
            match fs::symlink_metadata(&held) {
                Ok(held_meta) => {
                    let same_own_regular = !committed
                        && !held_meta.file_type().is_symlink()
                        && held_meta.file_type().is_file()
                        && is_same_regular_file(&meta, &held, None, None)?;
                    if same_own_regular {
                        fs::remove_file(&held)?;
                    } else {
                        let resume_dir = read_regular_file_checked(&checkpoint_path)
                            .ok()
                            .and_then(|b| serde_json::from_slice::<RestoreDirCheckpoint>(&b).ok())
                            .map(|c| (c.dev, c.ino));
                        restore_quarantined_object_lossless(
                            root,
                            &dest_dir,
                            &dest,
                            &held,
                            resume_dir,
                            |dev, ino| {
                                write_json_atomic(
                                    &scope,
                                    RESTORE_CHECKPOINT_NAME,
                                    &RestoreDirCheckpoint { dev, ino },
                                )
                            },
                        )?;
                    }
                    let _ = fs::remove_file(&checkpoint_path);
                    let _ = remove_tmp_files_in_dir(&scope);
                    let _ = fs::remove_dir(&scope);
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    if !committed {
                        check_attachment_directory(root, &dest_dir, false).map_err(|e| {
                            std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.message)
                        })?;
                        if is_same_regular_file(&meta, &dest, None, None)? {
                            match fs::remove_file(&dest) {
                                Ok(()) => {}
                                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                                Err(err) => return Err(err),
                            }
                        }
                    }
                    if scope_exists {
                        let _ = fs::remove_file(&checkpoint_path);
                        let _ = remove_tmp_files_in_dir(&scope);
                        let _ = fs::remove_dir(&scope);
                    }
                }
                Err(err) => return Err(err),
            }
            fs::remove_file(&path)
        })();
        if let Err(err) = step_result {
            log_deferred_recovery("legacy-pending-entry", &err);
        }
    }
    Ok(())
}

pub(crate) fn recover_bot_uploads(db: &DeskDb, root: &Path) -> Result<(), af_desk_db::DbError> {
    let root = fs::canonicalize(root)?;
    let staging_root = root.join(BOT_STAGING_ROOT);
    let has_staging = staging_root.try_exists()?;
    let has_legacy = root.join(BOT_LEGACY_PENDING).try_exists()?;
    if !has_staging && !has_legacy {
        return Ok(());
    }
    if has_staging {
        check_attachment_directory(&root, &staging_root, false).map_err(|err| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message)
        })?;
    }
    db.with_write_tx(|tx| {
        if has_staging {
            for entry in fs::read_dir(&staging_root)? {
                let entry = match entry {
                    Ok(e) => e,
                    Err(err) => {
                        log_deferred_recovery("staging-read-entry", &err);
                        continue;
                    }
                };
                let name = entry.file_name();
                let Some(name_str) = name.to_str() else {
                    continue;
                };
                if name_str == BOT_QUARANTINE_DIR {
                    let qdir = entry.path();
                    if let Err(err) = check_attachment_directory(&root, &qdir, false) {
                        log_deferred_recovery(
                            "quarantine-dir-check",
                            &std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message),
                        );
                        continue;
                    }
                    let q_entries = match fs::read_dir(&qdir) {
                        Ok(iter) => iter,
                        Err(err) => {
                            log_deferred_recovery("quarantine-read-dir", &err);
                            continue;
                        }
                    };
                    for q_entry in q_entries {
                        let q_entry = match q_entry {
                            Ok(e) => e,
                            Err(err) => {
                                log_deferred_recovery("quarantine-read-entry", &err);
                                continue;
                            }
                        };
                        match recover_quarantine_entry_dir(tx, &root, &q_entry.path()) {
                            Ok(()) => {}
                            Err(af_desk_db::DbError::Io(err)) => {
                                log_deferred_recovery("quarantine-entry", &err);
                            }
                            Err(err) => return Err(err),
                        }
                    }
                    continue;
                }
                if name_str.starts_with("req-") {
                    match recover_staged_request_dir(tx, &root, &entry.path()) {
                        Ok(()) => {}
                        Err(af_desk_db::DbError::Io(err)) => {
                            log_deferred_recovery("staged-request", &err);
                        }
                        Err(err) => return Err(err),
                    }
                }
            }
        }
        if has_legacy {
            recover_legacy_pending_dir(tx, &root)?;
        }
        Ok(())
    })
}

pub fn recover_bot_uploads_on_boot(db: &DeskDb, root: &Path) -> Result<(), af_desk_db::DbError> {
    match recover_bot_uploads(db, root) {
        Ok(()) => Ok(()),
        Err(af_desk_db::DbError::Io(err)) => {
            log_deferred_recovery("boot", &err);
            Ok(())
        }
        Err(err) => Err(err),
    }
}

pub fn stage_bot_uploads(
    data_dir: &Path,
    bot_id: &str,
    conversation_id: &str,
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    let safe_bot_id = sanitize_path_segment(bot_id, "default");
    let safe_conv_id = sanitize_path_segment(conversation_id, "default");
    let (sanitized, mut pending) =
        stage_chat_attachments(data_dir, &["bots", &safe_bot_id, &safe_conv_id], body)?;
    if pending.has_uploads() {
        pending.bot_scope = Some(BotUploadScope {
            bot_id: safe_bot_id,
            conversation_id: safe_conv_id,
        });
    }
    Ok((sanitized, pending))
}

#[derive(Default)]
pub struct PendingUploads {
    files: Vec<SavedChatAttachment>,
    contents: Vec<Vec<u8>>,
    data_dir: PathBuf,
    directory: PathBuf,
    bot_scope: Option<BotUploadScope>,
    staged_request_dir: Option<PathBuf>,
    staged_manifest: Option<StagedRequestManifest>,
    committed: bool,
    published: usize,
    published_identities: Vec<Option<(u64, u64)>>,
    #[cfg(unix)]
    published_dir_fd: Option<std::os::fd::OwnedFd>,
}

impl PendingUploads {
    pub fn files(&self) -> &[SavedChatAttachment] {
        &self.files
    }

    pub fn files_mut(&mut self) -> &mut [SavedChatAttachment] {
        &mut self.files
    }

    pub fn publish_room(
        &mut self,
        tx: &af_desk_db::rusqlite::Connection,
        room_id: &str,
    ) -> Result<Vec<String>, af_desk_db::DbError> {
        let now_ms = chrono::Utc::now().timestamp_millis();
        for (att, bytes) in self.files.iter().zip(&self.contents) {
            let rel_path = relative_attachment_path(&self.data_dir, &att.path)
                .ok_or_else(|| std::io::Error::other("invalid room attachment path"))?;
            let sha256 = format!("{:x}", Sha256::digest(bytes));
            af_desk_db::rooms::register_room_attachment_tx(
                tx,
                room_id,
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
                    thread_id: None,
                    item_id: None,
                },
            )?;
            af_desk_db::rooms::set_room_attachment_image_number_tx(
                tx,
                room_id,
                &att.id,
                att.image_number,
            )?;
            if att.is_image && att.image_number.is_none() {
                af_desk_db::write::set_policy_flag_on_tx(
                    tx,
                    &artifact_non_numberable_flag_key(&att.id),
                    "1",
                    now_ms,
                )?;
            }
        }
        self.publish()?;
        Ok(self.files.iter().map(|att| att.id.clone()).collect())
    }

    pub fn stage_bot_tx(
        &mut self,
        tx: &af_desk_db::rusqlite::Connection,
        owner_id: &str,
    ) -> Result<(), af_desk_db::DbError> {
        if !self.has_uploads() {
            return Ok(());
        }
        let scope = self.bot_scope.clone().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "bot upload scope missing")
        })?;
        check_attachment_directory(&self.data_dir, &self.directory, false).map_err(|err| {
            std::io::Error::new(std::io::ErrorKind::PermissionDenied, err.message)
        })?;
        for att in &self.files {
            match fs::symlink_metadata(&att.path) {
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "destination attachment path already exists",
                    )
                    .into());
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.into()),
            }
        }
        let staging_root = ensure_private_staging_root(&self.data_dir)?;
        let request_id = new_uuid();
        let req_dir = staging_root.join(format!("req-{request_id}"));
        create_private_dir(&req_dir)?;
        self.staged_request_dir = Some(req_dir.clone());

        let stage_res: Result<StagedRequestManifest, af_desk_db::DbError> = (|| {
            let now_ms = chrono::Utc::now().timestamp_millis();
            let mut entries = Vec::with_capacity(self.files.len());
            for (index, (att, bytes)) in self.files.iter().zip(&self.contents).enumerate() {
                let rel_path = relative_attachment_path(&self.data_dir, &att.path)
                    .ok_or_else(|| std::io::Error::other("invalid chat attachment path"))?;
                let file_name = att
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| std::io::Error::other("invalid attachment file name"))?
                    .to_string();
                let staged_name = format!("blob-{index}");
                let staged_path = req_dir.join(&staged_name);
                let meta = write_private_new_file(&staged_path, bytes)?;
                let sha256 = format!("{:x}", Sha256::digest(bytes));
                #[cfg(unix)]
                let (dev, ino) = {
                    let (d, i) = file_dev_ino(&meta);
                    (Some(d), Some(i))
                };
                #[cfg(not(unix))]
                let (dev, ino) = {
                    let _ = meta;
                    (None, None)
                };
                entries.push(StagedUploadEntry {
                    artifact_id: att.id.clone(),
                    bot_id: scope.bot_id.clone(),
                    conversation_id: scope.conversation_id.clone(),
                    file_name,
                    rel_path: rel_path.clone(),
                    staged_name,
                    size_bytes: bytes.len() as u64,
                    sha256: sha256.clone(),
                    dev,
                    ino,
                });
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
                        thread_id: None,
                        item_id: None,
                    },
                )?;
                if att.is_image && att.image_number.is_none() {
                    af_desk_db::write::set_policy_flag_on_tx(
                        tx,
                        &artifact_non_numberable_flag_key(&att.id),
                        "1",
                        now_ms,
                    )?;
                }
            }
            let manifest = StagedRequestManifest {
                version: 1,
                request_id,
                entries,
            };
            write_json_atomic(&req_dir, STAGED_MANIFEST_NAME, &manifest)?;
            Ok(manifest)
        })();

        match stage_res {
            Ok(manifest) => {
                self.staged_manifest = Some(manifest);
                Ok(())
            }
            Err(err) => {
                if let Some(dir) = self.staged_request_dir.take() {
                    let _ = remove_staged_request_dir(&dir);
                }
                self.staged_manifest = None;
                Err(err)
            }
        }
    }

    pub fn mark_committed(&mut self) {
        self.committed = true;
    }

    pub fn publish_committed(mut self) -> std::io::Result<Vec<SavedChatAttachment>> {
        if !self.has_uploads() {
            return Ok(Vec::new());
        }
        self.committed = true;
        let req_dir = self.staged_request_dir.clone().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "staged request directory missing",
            )
        })?;
        let manifest = self.staged_manifest.clone().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "staged request manifest missing",
            )
        })?;
        for entry in &manifest.entries {
            let staged_path = req_dir.join(&entry.staged_name);
            publish_verified_staged_file(&self.data_dir, &staged_path, entry)?;
        }
        let _ = remove_staged_request_dir(&req_dir);
        self.staged_request_dir = None;
        self.staged_manifest = None;
        Ok(std::mem::take(&mut self.files))
    }

    pub fn prepare_artifact_registrations(
        &self,
        data_dir: &Path,
    ) -> Vec<PreparedArtifactRegistration> {
        let mut prepared = Vec::with_capacity(self.files.len());
        for (att, bytes) in self.files.iter().zip(&self.contents) {
            let Some(rel_path) = relative_attachment_path(data_dir, &att.path) else {
                continue;
            };
            let sha256 = Some(format!("{:x}", Sha256::digest(bytes)));
            prepared.push(PreparedArtifactRegistration {
                att: att.clone(),
                rel_path,
                sha256,
            });
        }
        prepared
    }

    pub fn has_uploads(&self) -> bool {
        !self.files.is_empty()
    }

    pub fn artifact_ids(&self) -> Vec<String> {
        self.files.iter().map(|att| att.id.clone()).collect()
    }

    pub fn publish(&mut self) -> std::io::Result<()> {
        if !self.has_uploads() {
            return Ok(());
        }
        #[cfg(unix)]
        {
            use rustix::fs::{AtFlags, FileType, Mode, OFlags, openat, statat};

            let dir_fd = open_verified_attachment_dir_fd(&self.data_dir, &self.directory, true)?;
            self.published_dir_fd = Some(dir_fd);
            let file_flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            for (dest, bytes) in self.files.iter().zip(&self.contents) {
                let file_name = dest
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| is_single_safe_component(name))
                    .ok_or_else(|| {
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "attachment destination escapes session directory",
                        )
                    })?;
                if dest.path.parent() != Some(self.directory.as_path()) {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "attachment destination escapes session directory",
                    ));
                }
                let held_fd = self.published_dir_fd.as_ref().expect("published dir fd");
                let raw_fd = openat(held_fd, file_name, file_flags, Mode::from_raw_mode(0o600))
                    .map_err(std::io::Error::from)?;
                let mut file = fs::File::from(raw_fd);
                let meta = file.metadata()?;
                if !meta.file_type().is_file() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "published attachment is not a regular file",
                    ));
                }
                let id = file_dev_ino(&meta);
                self.published += 1;
                self.published_identities.push(Some(id));
                let st = statat(held_fd, file_name, AtFlags::SYMLINK_NOFOLLOW)
                    .map_err(std::io::Error::from)?;
                if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile
                    || stat_dev_ino(&st) != id
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "attachment path changed during publish",
                    ));
                }
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o600))?;
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            Ok(())
        }
        #[cfg(not(unix))]
        {
            check_attachment_directory(&self.data_dir, &self.directory, true)
                .map_err(|err| std::io::Error::other(err.message))?;
            let mut options = fs::OpenOptions::new();
            options.create_new(true).write(true);
            for (dest, bytes) in self.files.iter().zip(&self.contents) {
                if dest.path.parent() != Some(self.directory.as_path())
                    || dest
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_none_or(|name| !is_single_safe_component(name))
                {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "attachment destination escapes session directory",
                    ));
                }
                check_attachment_directory(&self.data_dir, &self.directory, false)
                    .map_err(|err| std::io::Error::other(err.message))?;
                let mut file = options.open(&dest.path)?;
                self.published += 1;
                self.published_identities.push(None);
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            Ok(())
        }
    }

    pub fn finish(mut self) -> Vec<SavedChatAttachment> {
        if self.published != self.files.len() {
            return Vec::new();
        }
        self.published = 0;
        self.published_identities.clear();
        #[cfg(unix)]
        {
            self.published_dir_fd = None;
        }
        std::mem::take(&mut self.files)
    }
}

#[cfg(unix)]
fn stat_dev_ino(st: &rustix::fs::Stat) -> (u64, u64) {
    (u64::try_from(st.st_dev).unwrap_or(0), st.st_ino)
}

#[cfg(unix)]
fn open_verified_attachment_dir_fd(
    data_dir: &Path,
    directory: &Path,
    create: bool,
) -> std::io::Result<std::os::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags, mkdirat, open, openat};
    use rustix::io::Errno;

    let dir_flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let rel = directory.strip_prefix(data_dir).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "attachment outside data dir",
        )
    })?;
    let mut cur_fd = open(data_dir, dir_flags, Mode::empty()).map_err(std::io::Error::from)?;
    let canon_data = fs::canonicalize(data_dir)?;
    let mut expected_canon = canon_data;
    for component in rel.components() {
        let seg = component.as_os_str();
        expected_canon.push(seg);
        let next_fd = match openat(&cur_fd, seg, dir_flags, Mode::empty()) {
            Ok(fd) => fd,
            Err(Errno::NOENT) if create => {
                match mkdirat(&cur_fd, seg, Mode::from_raw_mode(0o700)) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(err) => return Err(std::io::Error::from(err)),
                }
                openat(&cur_fd, seg, dir_flags, Mode::empty()).map_err(std::io::Error::from)?
            }
            Err(err) => return Err(std::io::Error::from(err)),
        };
        if create {
            let _ = rustix::fs::fchmod(&next_fd, Mode::from_raw_mode(0o700));
        }
        cur_fd = next_fd;
    }
    if fs::canonicalize(directory)? != expected_canon {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "attachment path escapes expected directory",
        ));
    }
    Ok(cur_fd)
}

#[cfg(unix)]
fn remove_published_file_at_fd(
    dir_fd: &std::os::fd::OwnedFd,
    path: &Path,
    expected_identity: Option<(u64, u64)>,
) {
    use rustix::fs::{AtFlags, FileType, statat, unlinkat};

    let Some(expected) = expected_identity else {
        return;
    };
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    if !is_single_safe_component(file_name) {
        return;
    }
    let Ok(st) = statat(dir_fd, file_name, AtFlags::SYMLINK_NOFOLLOW) else {
        return;
    };
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return;
    }
    if stat_dev_ino(&st) != expected {
        return;
    }
    let _ = unlinkat(dir_fd, file_name, AtFlags::empty());
}

#[cfg(not(unix))]
fn remove_published_file_if_exact(data_dir: &Path, directory: &Path, path: &Path) {
    if check_attachment_directory(data_dir, directory, false).is_err() {
        return;
    }
    if path.parent() != Some(directory) {
        return;
    }
    if path
        .file_name()
        .and_then(|name| name.to_str())
        .is_none_or(|name| !is_single_safe_component(name))
    {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return;
    }
    let _ = fs::remove_file(path);
}

impl Drop for PendingUploads {
    fn drop(&mut self) {
        if self.bot_scope.is_some() {
            if !self.committed
                && let Some(req_dir) = self.staged_request_dir.take()
            {
                let _ = remove_staged_request_dir(&req_dir);
            }
            return;
        }
        #[cfg(unix)]
        {
            if let Some(dir_fd) = self.published_dir_fd.as_ref() {
                for (idx, saved) in self.files.iter().take(self.published).enumerate() {
                    let expected = self.published_identities.get(idx).copied().flatten();
                    remove_published_file_at_fd(dir_fd, &saved.path, expected);
                }
            }
        }
        #[cfg(not(unix))]
        {
            for saved in self.files.iter().take(self.published) {
                remove_published_file_if_exact(&self.data_dir, &self.directory, &saved.path);
            }
        }
    }
}

pub fn prepare_room_uploads(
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

pub fn stage_session_uploads(
    data_dir: &Path,
    session_id: &str,
    body: &Value,
) -> Result<(Value, PendingUploads), AttachmentError> {
    let (scope_dir, safe_session_id) =
        session_attachments_segments(session_id).ok_or_else(|| {
            AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "invalid_session_id",
                "Session ID is required",
            )
        })?;
    stage_chat_attachments(data_dir, &[scope_dir, &safe_session_id], body)
}

fn storage_error(err: std::io::Error) -> AttachmentError {
    AttachmentError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "attachment_storage_failed",
        format!("Failed to persist attachment: {err}"),
    )
}

#[cfg(test)]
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
        let mut sanitized = body.clone();
        strip_client_image_numbers_in_body(&mut sanitized);
        return Ok((sanitized, PendingUploads::default()));
    };

    fs::create_dir_all(data_dir).map_err(storage_error)?;
    let data_dir = fs::canonicalize(data_dir).map_err(storage_error)?;
    let mut directory = data_dir.join("chat-attachments");
    directory.extend(scope_segments);
    check_attachment_directory(&data_dir, &directory, false)?;
    let mut pending = PendingUploads {
        data_dir,
        directory,
        contents: Vec::new(),
        files: Vec::new(),
        bot_scope: None,
        staged_request_dir: None,
        staged_manifest: None,
        committed: false,
        published: 0,
        published_identities: Vec::new(),
        #[cfg(unix)]
        published_dir_fd: None,
    };
    let mut metadata_values = Vec::with_capacity(prepared.len());
    for entry in prepared {
        match entry {
            PreparedAttachment::Passthrough(mut val) => {
                strip_client_image_number(&mut val);
                metadata_values.push(val);
            }
            PreparedAttachment::Upload {
                display_name,
                disk_safe_name,
                verified_mime,
                is_image,
                image_number,
                bytes,
            } => {
                let id = new_uuid();
                let disk_name = format!("{id}-{disk_safe_name}");
                let dest_path = pending.directory.join(&disk_name);
                let sha256 = format!("{:x}", Sha256::digest(&bytes));
                let saved_att = SavedChatAttachment {
                    id,
                    name: display_name,
                    mime_type: verified_mime.to_string(),
                    size_bytes: bytes.len(),
                    path: dest_path,
                    is_image,
                    image_number,
                };
                metadata_values.push(sanitized_attachment_json(&saved_att, Some(&sha256)));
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

pub fn relative_attachment_path(data_dir: &Path, path: &Path) -> Option<String> {
    let canon_data_dir = fs::canonicalize(data_dir).ok();
    let rel = path.strip_prefix(data_dir).ok().or_else(|| {
        canon_data_dir
            .as_deref()
            .and_then(|c| path.strip_prefix(c).ok())
    })?;
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    (!rel_str.is_empty()).then_some(rel_str)
}

pub fn load_room_turn_attachments(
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
            let is_image = file.kind == "image";
            let non_numberable = is_artifact_non_numberable(db, &id).map_err(|err| {
                af_desk_db::DbError::Conflict {
                    code: err.code,
                    message: err.message,
                }
            })?;
            let is_numberable =
                is_image && is_vision_safe_image_mime(&file.media_type) && !non_numberable;
            let image_number = db.room_attachment_image_number(room_id, &id)?;
            if !is_numberable && image_number.is_some() {
                return Err(af_desk_db::DbError::Conflict {
                    code: "corrupt_attachment_metadata",
                    message: format!("Non-vision room attachment {id} cannot have an image number"),
                });
            }
            Ok(SavedChatAttachment {
                id,
                name: file.name,
                mime_type: file.media_type,
                size_bytes: file.size_bytes as usize,
                path,
                is_image,
                image_number,
            })
        })
        .collect()
}

#[cfg(unix)]
pub fn open_regular_file_openat(path: &Path) -> Option<fs::File> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let parent = path.parent()?;
    let file_name = path.file_name()?;
    let dir_fd = open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file_fd = openat(
        &dir_fd,
        file_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    Some(fs::File::from(file_fd))
}

#[cfg(not(unix))]
pub fn open_regular_file_openat(path: &Path) -> Option<fs::File> {
    let parent = path.parent()?;
    let parent_meta = fs::symlink_metadata(parent).ok()?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return None;
    }
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink()
        || !meta.file_type().is_file()
        || meta.len() > MAX_SINGLE_ATTACHMENT_BYTES as u64
    {
        return None;
    }
    fs::OpenOptions::new().read(true).open(path).ok()
}

pub fn sha256_hex_file(path: &Path) -> Option<String> {
    let file = open_regular_file_openat(path)?;
    let opened_meta = file.metadata().ok()?;
    if !opened_meta.file_type().is_file() || opened_meta.len() > MAX_SINGLE_ATTACHMENT_BYTES as u64
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_SINGLE_ATTACHMENT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_SINGLE_ATTACHMENT_BYTES {
        return None;
    }
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Some(out)
}

const ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX: &str = "artifact_non_numberable:";

fn artifact_non_numberable_flag_key(artifact_id: &str) -> String {
    format!("{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{artifact_id}")
}

fn is_artifact_non_numberable(db: &DeskDb, artifact_id: &str) -> Result<bool, AttachmentError> {
    let key = artifact_non_numberable_flag_key(artifact_id);
    match db.get_policy_flag(&key) {
        Ok(val) => Ok(val.as_deref() == Some("1")),
        Err(_) => Err(AttachmentError::new(
            StatusCode::CONFLICT,
            "attachment_unavailable",
            format!("Referenced attachment {artifact_id} metadata is unavailable"),
        )),
    }
}

pub struct PreparedArtifactRegistration {
    att: SavedChatAttachment,
    rel_path: String,
    sha256: Option<String>,
}

pub fn prepare_saved_attachments_for_registration(
    data_dir: &Path,
    attachments: &[SavedChatAttachment],
) -> Vec<PreparedArtifactRegistration> {
    let mut prepared = Vec::with_capacity(attachments.len());
    for att in attachments {
        let Some(rel_path) = relative_attachment_path(data_dir, &att.path) else {
            continue;
        };
        let sha256 = sha256_hex_file(&att.path);
        prepared.push(PreparedArtifactRegistration {
            att: att.clone(),
            rel_path,
            sha256,
        });
    }
    prepared
}

pub fn register_saved_attachments_as_artifacts_on_tx(
    tx: &af_desk_db::rusqlite::Connection,
    project_id: Option<&str>,
    session_id: Option<&str>,
    thread_id: Option<&str>,
    item_id: Option<&str>,
    prepared: &[PreparedArtifactRegistration],
    now_ms: i64,
) -> Result<(), af_desk_db::DbError> {
    for entry in prepared {
        let att = &entry.att;
        let kind = if att.is_image { "image" } else { "file" };
        af_desk_db::write_sessions::register_artifact_tx(
            tx,
            &RegisterArtifactParams {
                id: &att.id,
                kind,
                name: &att.name,
                media_type: &att.mime_type,
                rel_path: &entry.rel_path,
                size_bytes: att.size_bytes as i64,
                sha256: entry.sha256.as_deref(),
                project_id,
                session_id,
                thread_id,
                item_id,
            },
        )?;
        if att.is_image && att.image_number.is_none() {
            af_desk_db::write::set_policy_flag_on_tx(
                tx,
                &artifact_non_numberable_flag_key(&att.id),
                "1",
                now_ms,
            )?;
        }
    }
    Ok(())
}

pub fn register_saved_attachments_as_artifacts_on_db(
    db: &DeskDb,
    data_dir: &Path,
    project_id: Option<&str>,
    session_id: Option<&str>,
    thread_id: Option<&str>,
    item_id: Option<&str>,
    attachments: &[SavedChatAttachment],
) -> Result<(), af_desk_db::DbError> {
    let prepared = prepare_saved_attachments_for_registration(data_dir, attachments);
    if prepared.is_empty() {
        return Ok(());
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    db.with_write_tx(|tx| {
        register_saved_attachments_as_artifacts_on_tx(
            tx, project_id, session_id, thread_id, item_id, &prepared, now_ms,
        )
    })
}

pub fn resolve_contained_attachment_file(data_dir: &Path, candidate: &Path) -> Option<PathBuf> {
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

fn verify_artifact_file_size_and_hash(
    meta: &fs::Metadata,
    path: &Path,
    art: &af_desk_db::ArtifactRecord,
) -> Option<()> {
    let expected_size = u64::try_from(art.size_bytes).ok()?;
    if meta.len() != expected_size {
        return None;
    }
    let expected_sha = art
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    if sha256_hex_file(path).as_deref() != Some(expected_sha) {
        return None;
    }
    Some(())
}

fn check_attachment_sizes(
    entry_size: usize,
    total_bytes: &mut usize,
) -> Result<(), AttachmentError> {
    if entry_size > MAX_SINGLE_ATTACHMENT_BYTES {
        return Err(AttachmentError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "attachment_too_large",
            format!(
                "Single attachment exceeds maximum size of {} bytes",
                MAX_SINGLE_ATTACHMENT_BYTES
            ),
        ));
    }
    *total_bytes = total_bytes.saturating_add(entry_size);
    if *total_bytes > MAX_TOTAL_ATTACHMENT_BYTES {
        return Err(AttachmentError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "attachment_too_large",
            format!(
                "Total attachments exceed maximum size of {} bytes",
                MAX_TOTAL_ATTACHMENT_BYTES
            ),
        ));
    }
    Ok(())
}

fn verify_existing_artifact_ref(
    data_dir: &Path,
    db: &DeskDb,
    id_str: &str,
    total_bytes: &mut usize,
) -> Result<(SavedChatAttachment, bool, Value), AttachmentError> {
    let art = db.get_artifact(id_str).map_err(|_| {
        AttachmentError::new(
            StatusCode::CONFLICT,
            "attachment_unavailable",
            format!("Referenced attachment {id_str} is unavailable"),
        )
    })?;
    let path = resolve_contained_attachment_file(data_dir, &data_dir.join(&art.path)).ok_or_else(
        || {
            AttachmentError::new(
                StatusCode::CONFLICT,
                "attachment_unavailable",
                format!("Referenced attachment {id_str} is unavailable"),
            )
        },
    )?;
    let meta = fs::symlink_metadata(&path)
        .ok()
        .filter(|m| m.file_type().is_file())
        .ok_or_else(|| {
            AttachmentError::new(
                StatusCode::CONFLICT,
                "attachment_unavailable",
                format!("Referenced attachment {id_str} is unavailable"),
            )
        })?;
    let effective_len = meta.len().max(u64::try_from(art.size_bytes).unwrap_or(0));
    let entry_size = usize::try_from(effective_len).unwrap_or(usize::MAX);
    check_attachment_sizes(entry_size, total_bytes)?;
    verify_artifact_file_size_and_hash(&meta, &path, &art).ok_or_else(|| {
        AttachmentError::new(
            StatusCode::CONFLICT,
            "attachment_unavailable",
            format!("Referenced attachment {id_str} is unavailable"),
        )
    })?;
    let non_numberable = is_artifact_non_numberable(db, &art.id)?;
    let is_image = art.kind == "image" && is_vision_safe_image_mime(&art.media_type);
    let eligible = is_image && !non_numberable;
    let saved = SavedChatAttachment {
        id: art.id,
        name: art.name,
        mime_type: art.media_type,
        size_bytes: entry_size,
        path,
        is_image,
        image_number: None,
    };
    let meta_json = sanitized_attachment_json(&saved, art.sha256.as_deref());
    Ok((saved, eligible, meta_json))
}

pub fn prevalidate_body_attachments_on_db(
    body: &Value,
    data_dir: &Path,
    db: &DeskDb,
) -> Result<(), AttachmentError> {
    let Some(items) = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
    else {
        return Ok(());
    };
    if items.is_empty() {
        return Ok(());
    }
    if items.len() > MAX_CHAT_ATTACHMENTS {
        return Err(AttachmentError::new(
            StatusCode::BAD_REQUEST,
            "too_many_attachments",
            format!("At most {MAX_CHAT_ATTACHMENTS} attachments are allowed per message"),
        ));
    }
    let has_inline_upload = items.iter().any(|item| extract_raw_base64(item).is_some());
    let mut prepared_uploads = if has_inline_upload {
        prepare_chat_attachments(body, true)?.unwrap_or_default()
    } else {
        Vec::new()
    }
    .into_iter();
    let mut seen_artifact_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut total_bytes: usize = 0;
    for item in items {
        if has_inline_upload
            && let Some(PreparedAttachment::Upload { bytes, .. }) = prepared_uploads.next()
        {
            check_attachment_sizes(bytes.len(), &mut total_bytes)?;
            continue;
        }
        let aid = af_desk_db::write_sessions::attachment_artifact_id(item).map(ToString::to_string);
        if let Some(ref id_str) = aid
            && !seen_artifact_ids.insert(id_str.clone())
        {
            return Err(AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "duplicate_attachment",
                format!("Duplicate attachment {id_str} is not allowed in a single message"),
            ));
        }
        if let Some(id_str) = aid {
            let _ = verify_existing_artifact_ref(data_dir, db, &id_str, &mut total_bytes)?;
            continue;
        }
        if let Some(raw_path) = item
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(path) = resolve_contained_attachment_file(data_dir, Path::new(raw_path))
        {
            let size_bytes = fs::metadata(&path)
                .ok()
                .map(|m| usize::try_from(m.len()).unwrap_or(usize::MAX))
                .unwrap_or(0);
            check_attachment_sizes(size_bytes, &mut total_bytes)?;
        }
    }
    Ok(())
}

pub fn resolve_and_assign_body_attachments_on_db(
    body: &mut Value,
    data_dir: &Path,
    db: &DeskDb,
    uploaded: &mut [SavedChatAttachment],
) -> Result<Vec<SavedChatAttachment>, AttachmentError> {
    let raw_items = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
        .cloned();
    let Some(items) = raw_items else {
        return Ok(Vec::new());
    };
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() > MAX_CHAT_ATTACHMENTS {
        return Err(AttachmentError::new(
            StatusCode::BAD_REQUEST,
            "too_many_attachments",
            format!("At most {MAX_CHAT_ATTACHMENTS} attachments are allowed per message"),
        ));
    }

    let mut seen_artifact_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut total_bytes: usize = 0;
    let mut entries: Vec<(SavedChatAttachment, bool, Value)> = Vec::with_capacity(items.len());
    for mut item in items {
        strip_client_image_number(&mut item);
        let aid =
            af_desk_db::write_sessions::attachment_artifact_id(&item).map(ToString::to_string);
        if let Some(ref id_str) = aid
            && !seen_artifact_ids.insert(id_str.clone())
        {
            return Err(AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "duplicate_attachment",
                format!("Duplicate attachment {id_str} is not allowed in a single message"),
            ));
        }
        if let Some(ref id_str) = aid
            && let Some(up) = uploaded.iter().find(|u| u.id == *id_str)
        {
            check_attachment_sizes(up.size_bytes, &mut total_bytes)?;
            let eligible = up.is_image && up.image_number.is_some();
            entries.push((up.clone(), eligible, item));
            continue;
        }
        if let Some(id_str) = aid {
            entries.push(verify_existing_artifact_ref(
                data_dir,
                db,
                &id_str,
                &mut total_bytes,
            )?);
            continue;
        }
        if let Some(raw_path) = item
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(path) = resolve_contained_attachment_file(data_dir, Path::new(raw_path))
        {
            let mime_type = item
                .get("mimeType")
                .or_else(|| item.get("mediaType"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .and_then(infer_mime_from_name)
                        .map(ToString::to_string)
                })
                .unwrap_or_else(|| "application/octet-stream".to_string());
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .or_else(|| {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .map(ToString::to_string)
                })
                .unwrap_or_else(|| "attachment".to_string());
            let size_bytes = fs::metadata(&path)
                .ok()
                .map(|m| usize::try_from(m.len()).unwrap_or(usize::MAX))
                .unwrap_or(0);
            if size_bytes > MAX_SINGLE_ATTACHMENT_BYTES {
                return Err(AttachmentError::new(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "attachment_too_large",
                    format!(
                        "Single attachment exceeds maximum size of {} bytes",
                        MAX_SINGLE_ATTACHMENT_BYTES
                    ),
                ));
            }
            total_bytes = total_bytes.saturating_add(size_bytes);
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
            let saved = SavedChatAttachment {
                id: new_uuid(),
                name,
                mime_type: mime_type.clone(),
                size_bytes,
                path,
                is_image: is_vision_safe_image_mime(&mime_type),
                image_number: None,
            };
            entries.push((saved, false, item));
        }
    }

    let mut next_num: u32 = 0;
    let mut updated_items: Vec<Value> = Vec::with_capacity(entries.len());
    let mut resolved: Vec<SavedChatAttachment> = Vec::with_capacity(entries.len());
    for (mut att, eligible, mut meta) in entries {
        if eligible {
            next_num = next_num.saturating_add(1);
            att.image_number = Some(next_num);
        } else {
            att.image_number = None;
        }
        if let Some(up) = uploaded.iter_mut().find(|u| u.id == att.id) {
            up.image_number = att.image_number;
        }
        if let Some(obj) = meta.as_object_mut() {
            obj.insert("imageNumber".to_string(), json!(att.image_number));
        }
        updated_items.push(meta);
        resolved.push(att);
    }

    if let Some(obj) = body.as_object_mut() {
        if obj.contains_key("attachments") {
            obj.insert(
                "attachments".to_string(),
                Value::Array(updated_items.clone()),
            );
        }
        if let Some(input_obj) = obj.get_mut("input").and_then(Value::as_object_mut)
            && input_obj.contains_key("attachments")
        {
            input_obj.insert("attachments".to_string(), Value::Array(updated_items));
        }
    }

    Ok(resolved)
}

fn rehydrate_saved_attachments_inner(
    items: &[Value],
    data_dir: &Path,
    db: Option<&DeskDb>,
    strict_numbered: bool,
) -> Result<Vec<SavedChatAttachment>, AttachmentError> {
    let mut out = Vec::new();
    for item in items {
        let mut image_number = match item.get("imageNumber") {
            None | Some(Value::Null) => None,
            Some(Value::Number(num)) => match num.as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(n) if (1..=MAX_CHAT_ATTACHMENTS as u32).contains(&n) => Some(n),
                _ => {
                    return Err(AttachmentError::new(
                        StatusCode::CONFLICT,
                        "corrupt_attachment_metadata",
                        "Invalid attachment imageNumber metadata",
                    ));
                }
            },
            Some(_) => {
                return Err(AttachmentError::new(
                    StatusCode::CONFLICT,
                    "corrupt_attachment_metadata",
                    "Invalid attachment imageNumber metadata",
                ));
            }
        };
        let unavailable = |num: u32| {
            AttachmentError::new(
                StatusCode::CONFLICT,
                "attachment_unavailable",
                format!("Numbered image attachment #{num} is unavailable"),
            )
        };

        let artifact_id = af_desk_db::write_sessions::attachment_artifact_id(item);
        let artifact_meta = match (artifact_id, db) {
            (Some(aid), Some(db_ref)) => db_ref.get_artifact(aid).ok(),
            _ => None,
        };
        if artifact_id.is_some() && db.is_some() && artifact_meta.is_none() {
            if strict_numbered && let Some(num) = image_number {
                return Err(unavailable(num));
            }
            continue;
        }

        let resolved_path = if let Some(ref art) = artifact_meta {
            let candidate = data_dir.join(&art.path);
            resolve_contained_attachment_file(data_dir, &candidate)
        } else {
            item.get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .and_then(|raw| resolve_contained_attachment_file(data_dir, Path::new(raw)))
        };

        let Some(path) = resolved_path else {
            if strict_numbered && let Some(num) = image_number {
                return Err(unavailable(num));
            }
            continue;
        };

        let expected_sha = artifact_meta
            .as_ref()
            .and_then(|a| a.sha256.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                item.get("sha256")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            });
        let expected_size = artifact_meta
            .as_ref()
            .and_then(|a| u64::try_from(a.size_bytes).ok())
            .or_else(|| item.get("sizeBytes").and_then(Value::as_u64));
        if strict_numbered
            && let Some(num) = image_number
            && expected_sha.is_none()
        {
            return Err(unavailable(num));
        }
        if expected_sha.is_some() || expected_size.is_some() {
            let Ok(meta) = fs::symlink_metadata(&path) else {
                if strict_numbered && let Some(num) = image_number {
                    return Err(unavailable(num));
                }
                continue;
            };
            let size_bad = expected_size.is_some_and(|exp| meta.len() != exp);
            let sha_bad =
                expected_sha.is_some_and(|exp| sha256_hex_file(&path).as_deref() != Some(exp));
            if !meta.file_type().is_file() || size_bad || sha_bad {
                if strict_numbered && let Some(num) = image_number {
                    return Err(unavailable(num));
                }
                continue;
            }
        }
        let mime_type = artifact_meta
            .as_ref()
            .map(|a| a.media_type.clone())
            .or_else(|| {
                item.get("mimeType")
                    .or_else(|| item.get("mediaType"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(infer_mime_from_name)
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let is_image = if let Some(ref art) = artifact_meta {
            art.kind == "image" && is_vision_safe_image_mime(&art.media_type)
        } else {
            is_vision_safe_image_mime(&mime_type)
        };
        let non_numberable = match (&artifact_meta, db) {
            (Some(art), Some(db_ref)) => is_artifact_non_numberable(db_ref, &art.id)?,
            _ => false,
        };
        if (!is_image || non_numberable)
            && let Some(num) = image_number
        {
            if strict_numbered {
                return Err(AttachmentError::new(
                    StatusCode::CONFLICT,
                    "corrupt_attachment_metadata",
                    format!("Non-vision attachment cannot have image number #{num}"),
                ));
            }
            image_number = None;
        }
        let name = artifact_meta
            .as_ref()
            .map(|a| a.name.clone())
            .or_else(|| {
                item.get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
            })
            .or_else(|| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .map(ToString::to_string)
            })
            .unwrap_or_else(|| "attachment".to_string());
        let size_bytes = artifact_meta
            .as_ref()
            .map(|a| a.size_bytes.max(0) as usize)
            .or_else(|| {
                item.get("sizeBytes")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
            })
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
            image_number,
        });
    }
    Ok(out)
}

pub fn rehydrate_saved_attachments_checked(
    items: &[Value],
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Result<Vec<SavedChatAttachment>, AttachmentError> {
    rehydrate_saved_attachments_inner(items, data_dir, db, true)
}

pub fn rehydrate_saved_attachments(
    items: &[Value],
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Vec<SavedChatAttachment> {
    rehydrate_saved_attachments_inner(items, data_dir, db, false).unwrap_or_default()
}

pub fn rehydrate_saved_attachments_from_body_checked(
    body: &Value,
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Result<Vec<SavedChatAttachment>, AttachmentError> {
    let Some(items) = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array)
    else {
        return Ok(Vec::new());
    };
    rehydrate_saved_attachments_checked(items, data_dir, db)
}

pub fn rehydrate_saved_attachments_from_body(
    body: &Value,
    data_dir: &Path,
    db: Option<&DeskDb>,
) -> Vec<SavedChatAttachment> {
    rehydrate_saved_attachments_from_body_checked(body, data_dir, db).unwrap_or_default()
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

fn verify_image_magic(mime: &str, bytes: &[u8]) -> Option<&'static str> {
    let normalized = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "image/jpeg" | "image/jpg" => {
            (bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF)
                .then_some("image/jpeg")
        }
        "image/png" => bytes
            .starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A])
            .then_some("image/png"),
        "image/gif" => {
            (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")).then_some("image/gif")
        }
        "image/webp" => (bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
            .then_some("image/webp"),
        _ => None,
    }
}

fn verify_no_symlink_components_under(
    path: &Path,
    allowed_roots: &[PathBuf],
) -> Result<(PathBuf, PathBuf), String> {
    let mut matched_root: Option<(PathBuf, PathBuf)> = None;
    for root in allowed_roots {
        if root.as_os_str().is_empty() || !root.is_absolute() {
            continue;
        }
        let Ok(canon_root) = fs::canonicalize(root) else {
            continue;
        };
        let suffix_match = path
            .strip_prefix(root)
            .ok()
            .map(|rel| (root.clone(), rel))
            .or_else(|| {
                path.strip_prefix(&canon_root)
                    .ok()
                    .map(|rel| (canon_root.clone(), rel))
            });
        let Some((base, rel)) = suffix_match else {
            continue;
        };
        let components: Vec<std::path::Component<'_>> = rel.components().collect();
        if components.is_empty()
            || components
                .iter()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            continue;
        }
        let mut cursor = base;
        let mut ok = true;
        for (idx, comp) in components.iter().enumerate() {
            cursor.push(comp.as_os_str());
            let Ok(meta) = fs::symlink_metadata(&cursor) else {
                ok = false;
                break;
            };
            let is_last = idx + 1 == components.len();
            if meta.file_type().is_symlink() {
                return Err("image attachment path traverses a symbolic link".to_string());
            }
            if is_last {
                if !meta.file_type().is_file() {
                    return Err("image attachment is not a regular file".to_string());
                }
            } else if !meta.file_type().is_dir() {
                return Err("image attachment ancestor is not a regular directory".to_string());
            }
        }
        if ok {
            let canon_path =
                fs::canonicalize(path).map_err(|err| format!("file canonicalize failed: {err}"))?;
            if canon_path.starts_with(&canon_root) {
                matched_root = Some((canon_root, canon_path));
                break;
            }
        }
    }
    matched_root.ok_or_else(|| "image attachment is outside allowed directory".to_string())
}

pub fn read_verified_image_attachment(
    att: &SavedChatAttachment,
    allowed_roots: &[PathBuf],
) -> Result<(Vec<u8>, &'static str), String> {
    if !att.is_image || !is_vision_safe_image_mime(&att.mime_type) {
        return Err("unsupported image mime type".to_string());
    }
    if allowed_roots.is_empty() {
        return Err("no allowed image attachment roots configured".to_string());
    }
    let path = &att.path;
    if path.as_os_str().is_empty()
        || !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || path.as_os_str().as_encoded_bytes().contains(&0)
    {
        return Err("invalid image attachment path".to_string());
    }
    let parent = path
        .parent()
        .ok_or_else(|| "image attachment path has no parent".to_string())?;
    let file_name = path
        .file_name()
        .ok_or_else(|| "image attachment path has no file name".to_string())?;
    let parent_meta =
        fs::symlink_metadata(parent).map_err(|err| format!("parent metadata failed: {err}"))?;
    if parent_meta.file_type().is_symlink() || !parent_meta.file_type().is_dir() {
        return Err("image attachment parent is not a regular directory".to_string());
    }
    let link_meta =
        fs::symlink_metadata(path).map_err(|err| format!("file metadata failed: {err}"))?;
    if link_meta.file_type().is_symlink() || !link_meta.file_type().is_file() {
        return Err("image attachment is not a regular file".to_string());
    }
    let (_canon_root, canon_path) = verify_no_symlink_components_under(path, allowed_roots)?;
    let canon_parent =
        fs::canonicalize(parent).map_err(|err| format!("parent canonicalize failed: {err}"))?;
    if canon_path != canon_parent.join(file_name) {
        return Err("image attachment path traverses a symbolic link".to_string());
    }
    let file = open_regular_file_openat(path)
        .ok_or_else(|| "image attachment could not be opened safely".to_string())?;
    let opened_meta = file
        .metadata()
        .map_err(|err| format!("opened handle metadata failed: {err}"))?;
    if opened_meta.file_type().is_symlink() || !opened_meta.file_type().is_file() {
        return Err("opened image attachment is not a regular file".to_string());
    }
    #[cfg(unix)]
    if file_dev_ino(&opened_meta) != file_dev_ino(&link_meta) {
        return Err("image attachment identity changed during open".to_string());
    }
    let max_bytes = MAX_SINGLE_ATTACHMENT_BYTES as u64;
    if opened_meta.len() == 0 || opened_meta.len() > max_bytes {
        return Err(format!(
            "invalid image attachment size ({} bytes)",
            opened_meta.len()
        ));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("failed to read image attachment: {err}"))?;
    if bytes.is_empty() || bytes.len() > MAX_SINGLE_ATTACHMENT_BYTES {
        return Err(format!(
            "invalid image attachment size ({} bytes)",
            bytes.len()
        ));
    }
    let verified_mime = verify_image_magic(&att.mime_type, &bytes)
        .ok_or_else(|| "image attachment failed magic-byte verification".to_string())?;
    Ok((bytes, verified_mime))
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
            if verify_image_magic(&normalized, bytes).is_some() {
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
            if verify_image_magic(&normalized, bytes).is_some() {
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
            if verify_image_magic(&normalized, bytes).is_some() {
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
            if verify_image_magic(&normalized, bytes).is_some() {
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
    } else {
        let rest = bytes.strip_prefix(&[0xFE, 0xFF])?;
        (false, rest)
    };
    if !payload.len().is_multiple_of(2) {
        return Some(Err(AttachmentError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_attachment_type",
            "UTF-16 text attachment has odd byte length",
        )));
    }
    let units = payload.as_chunks::<2>().0.iter().map(|pair| {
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
    let canon_data = fs::canonicalize(data_dir).map_err(storage_error)?;
    let mut cur = data_dir.to_path_buf();
    let mut expected_canon = canon_data;
    for seg in directory
        .strip_prefix(data_dir)
        .expect("attachment under data directory")
    {
        cur.push(seg);
        expected_canon.push(seg);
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
        if fs::canonicalize(&cur).map_err(storage_error)? != expected_canon {
            return Err(AttachmentError::new(
                StatusCode::FORBIDDEN,
                "attachment_path_escape",
                "Attachment path escapes expected directory",
            ));
        }
        if create {
            set_attachment_dir_mode(&cur);
        }
    }
    if fs::canonicalize(&cur).map_err(storage_error)? != expected_canon {
        return Err(AttachmentError::new(
            StatusCode::FORBIDDEN,
            "attachment_path_escape",
            "Attachment path escapes expected directory",
        ));
    }
    Ok(())
}

pub fn decode_base64_relaxed(encoded: &str) -> Option<Vec<u8>> {
    let compact: Vec<u8> = encoded
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if compact.is_empty() || !compact.len().is_multiple_of(4) {
        return None;
    }
    let mut decoded = Vec::with_capacity(compact.len() / 4 * 3);
    for (idx, group) in compact.as_chunks::<4>().0.iter().enumerate() {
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
    fn ensure_session_attachments_dir_creates_scoped_dir_and_rejects_symlink() {
        let root = std::env::temp_dir().join(format!("af-chat-ensure-{}", new_uuid()));
        fs::create_dir_all(&root).unwrap();
        let created = ensure_session_attachments_dir(&root, "s-first-turn").expect("created dir");
        assert!(created.is_dir());
        assert!(
            created
                .parent()
                .is_some_and(|p| p.ends_with("chat-attachments/sessions-v2"))
        );
        assert_eq!(
            created.file_name().and_then(|s| s.to_str()),
            Some(af_desk_db::write::sha256_lower_hex(b"s-first-turn").as_str())
        );

        let ids = ["a.b", "ab", "a_b", "a-b", "Ab", "a__b"];
        let mut dirs = std::collections::BTreeSet::new();
        for sid in ids {
            let ensured = ensure_session_attachments_dir(&root, sid).expect("ensured dir");
            let looked_up = session_attachments_dir_if_exists(&root, sid).expect("lookup dir");
            assert_eq!(ensured, looked_up, "mismatch for {sid}");
            assert!(
                ensured
                    .parent()
                    .is_some_and(|p| p.ends_with("chat-attachments/sessions-v2"))
            );
            assert!(dirs.insert(ensured), "collision for {sid}");
        }
        assert_eq!(dirs.len(), ids.len());

        let legacy_ab = root.join("chat-attachments").join("sessions").join("ab");
        fs::create_dir_all(&legacy_ab).unwrap();
        fs::write(legacy_ab.join("secret.txt"), b"legacy-a-dot-b").unwrap();
        let legacy_double = root.join("chat-attachments").join("sessions").join("a__b");
        fs::create_dir_all(&legacy_double).unwrap();
        fs::write(legacy_double.join("legacy.txt"), b"legacy-only").unwrap();
        let dir_underscore = ensure_session_attachments_dir(&root, "a_b").expect("a_b dir");
        assert!(
            dir_underscore
                .parent()
                .is_some_and(|p| p.ends_with("chat-attachments/sessions-v2"))
        );
        assert!(!dir_underscore.join("legacy.txt").exists());
        assert_ne!(dir_underscore, fs::canonicalize(&legacy_double).unwrap());

        let ab_hash = af_desk_db::write::sha256_lower_hex(b"ab");
        let ab_fresh_root = std::env::temp_dir().join(format!("af-chat-legacy-ab-{}", new_uuid()));
        let ab_legacy = ab_fresh_root
            .join("chat-attachments")
            .join("sessions")
            .join("ab");
        fs::create_dir_all(&ab_legacy).unwrap();
        fs::write(ab_legacy.join("secret.txt"), b"legacy-a-dot-b").unwrap();
        assert!(session_attachments_dir_if_exists(&ab_fresh_root, "ab").is_none());
        let ab_ensured = ensure_session_attachments_dir(&ab_fresh_root, "ab").expect("ab v2");
        assert!(ab_ensured.ends_with(Path::new(&format!(
            "chat-attachments/sessions-v2/{ab_hash}"
        ))));
        assert!(!ab_ensured.join("secret.txt").exists());
        assert_ne!(ab_ensured, fs::canonicalize(&ab_legacy).unwrap());

        let upper_body = json!({
            "attachments": [{
                "name": "note.txt",
                "mimeType": "text/plain",
                "dataBase64": "dXBwZXI="
            }]
        });
        let lower_body = json!({
            "attachments": [{
                "name": "note.txt",
                "mimeType": "text/plain",
                "dataBase64": "bG93ZXI="
            }]
        });
        let (_, ab_saved) =
            ingest_chat_attachments(&ab_fresh_root, "sessions", "ab", &lower_body).unwrap();
        assert_eq!(ab_saved[0].path.parent(), Some(ab_ensured.as_path()));
        let looked_up_ab = session_attachments_dir_if_exists(&ab_fresh_root, "ab").unwrap();
        assert_eq!(looked_up_ab, ab_ensured);
        fs::remove_dir_all(&looked_up_ab).unwrap();
        assert_eq!(
            fs::read(ab_legacy.join("secret.txt")).unwrap(),
            b"legacy-a-dot-b"
        );
        fs::remove_dir_all(&ab_fresh_root).unwrap();

        let (_, saved_upper) =
            ingest_chat_attachments(&root, "sessions", "Ab", &upper_body).unwrap();
        let (_, saved_lower) =
            ingest_chat_attachments(&root, "sessions", "ab", &lower_body).unwrap();
        assert_eq!(
            saved_upper[0].path.parent(),
            ensure_session_attachments_dir(&root, "Ab").as_deref()
        );
        assert_eq!(
            saved_lower[0].path.parent(),
            ensure_session_attachments_dir(&root, "ab").as_deref()
        );
        assert_ne!(saved_upper[0].path.parent(), saved_lower[0].path.parent());
        assert_eq!(fs::read(&saved_upper[0].path).unwrap(), b"upper");
        assert_eq!(fs::read(&saved_lower[0].path).unwrap(), b"lower");
        assert_eq!(
            fs::read(legacy_ab.join("secret.txt")).unwrap(),
            b"legacy-a-dot-b"
        );

        let (_, saved_dot) =
            ingest_chat_attachments(&root, "sessions", "a.b", &upper_body).unwrap();
        assert_eq!(
            saved_dot[0].path.parent(),
            ensure_session_attachments_dir(&root, "a.b").as_deref()
        );
        assert_ne!(saved_dot[0].path.parent(), saved_lower[0].path.parent());

        let long_a = format!("{}a", "x".repeat(130));
        let long_b = format!("{}b", "x".repeat(130));
        let dir_long_a = ensure_session_attachments_dir(&root, &long_a).expect("long a dir");
        let dir_long_b = ensure_session_attachments_dir(&root, &long_b).expect("long b dir");
        assert_ne!(dir_long_a, dir_long_b);
        assert!(
            dir_long_a
                .parent()
                .is_some_and(|p| p.ends_with("chat-attachments/sessions-v2"))
        );
        assert!(
            dir_long_a
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        );

        assert!(ensure_session_attachments_dir(&root, "").is_none());
        assert!(session_attachments_dir_if_exists(&root, "").is_none());
        let Err(err) = stage_session_uploads(&root, "", &json!({})) else {
            panic!("expected invalid_session_id error");
        };
        assert_eq!(err.code, "invalid_session_id");

        #[cfg(unix)]
        {
            let evil_root = std::env::temp_dir().join(format!("af-chat-ensure-sym-{}", new_uuid()));
            let outside = std::env::temp_dir().join(format!("af-chat-ensure-out-{}", new_uuid()));
            fs::create_dir_all(&evil_root).unwrap();
            fs::create_dir_all(&outside).unwrap();
            std::os::unix::fs::symlink(&outside, evil_root.join("chat-attachments"))
                .expect("symlink");
            assert!(ensure_session_attachments_dir(&evil_root, "s1").is_none());
            assert!(ensure_session_attachments_dir(&evil_root, "Ab").is_none());
            fs::remove_dir_all(&evil_root).unwrap();

            let evil_v2 = std::env::temp_dir().join(format!("af-chat-ensure-v2-{}", new_uuid()));
            fs::create_dir_all(evil_v2.join("chat-attachments")).unwrap();
            std::os::unix::fs::symlink(&outside, evil_v2.join("chat-attachments/sessions"))
                .expect("symlink sessions");
            std::os::unix::fs::symlink(&outside, evil_v2.join("chat-attachments/sessions-v2"))
                .expect("symlink sessions-v2");
            assert!(ensure_session_attachments_dir(&evil_v2, "s1").is_none());
            assert!(ensure_session_attachments_dir(&evil_v2, "Ab").is_none());
            assert!(session_attachments_dir_if_exists(&evil_v2, "s1").is_none());
            assert!(session_attachments_dir_if_exists(&evil_v2, "Ab").is_none());
            fs::remove_dir_all(&evil_v2).unwrap();

            let cross = std::env::temp_dir().join(format!("af-chat-cross-sym-{}", new_uuid()));
            let target_hash = af_desk_db::write::sha256_lower_hex(b"Ab");
            let sessions_dir = cross.join("chat-attachments").join("sessions");
            fs::create_dir_all(sessions_dir.join(&target_hash)).unwrap();
            std::os::unix::fs::symlink(&sessions_dir, cross.join("chat-attachments/sessions-v2"))
                .expect("symlink sessions-v2 to sessions");
            assert!(session_attachments_dir_if_exists(&cross, "Ab").is_none());
            assert!(ensure_session_attachments_dir(&cross, "Ab").is_none());
            fs::remove_dir_all(&cross).unwrap();

            let swap_root = std::env::temp_dir().join(format!("af-chat-swap-{}", new_uuid()));
            fs::create_dir_all(&swap_root).unwrap();
            let dir_b = ensure_session_attachments_dir(&swap_root, "beta").expect("beta dir");
            let beta_secret = dir_b.join("secret.txt");
            fs::write(&beta_secret, b"beta-secret").unwrap();
            let hash_a = af_desk_db::write::sha256_lower_hex(b"alpha");
            let v2_root = swap_root.join("chat-attachments/sessions-v2");
            let (_, mut pending_pub) =
                stage_session_uploads(&swap_root, "alpha", &lower_body).expect("stage alpha");
            std::os::unix::fs::symlink(&dir_b, v2_root.join(&hash_a))
                .expect("symlink alpha to beta");
            assert!(session_attachments_dir_if_exists(&swap_root, "alpha").is_none());
            assert!(ensure_session_attachments_dir(&swap_root, "alpha").is_none());
            assert!(pending_pub.publish().is_err());
            drop(pending_pub);
            assert_eq!(fs::read(&beta_secret).unwrap(), b"beta-secret");
            assert_eq!(fs::read_dir(&dir_b).unwrap().count(), 1);
            fs::remove_file(v2_root.join(&hash_a)).unwrap();

            let (_, mut pending_drop) =
                stage_session_uploads(&swap_root, "alpha", &lower_body).expect("stage alpha drop");
            pending_drop.publish().expect("publish alpha");
            let alpha_file = pending_drop.files()[0].path.clone();
            let alpha_file_name = alpha_file.file_name().unwrap().to_owned();
            let backup_a = swap_root.join("alpha-backup");
            fs::rename(v2_root.join(&hash_a), &backup_a).unwrap();
            let beta_decoy = dir_b.join(&alpha_file_name);
            fs::write(&beta_decoy, b"beta-decoy").unwrap();
            std::os::unix::fs::symlink(&dir_b, v2_root.join(&hash_a))
                .expect("swap alpha to beta before drop");
            drop(pending_drop);
            assert_eq!(fs::read(&beta_decoy).unwrap(), b"beta-decoy");
            assert!(!backup_a.join(&alpha_file_name).exists());
            fs::remove_file(v2_root.join(&hash_a)).unwrap();
            fs::rename(&backup_a, v2_root.join(&hash_a)).unwrap();

            let (_, mut pending_parent_swap) =
                stage_session_uploads(&swap_root, "alpha", &lower_body)
                    .expect("stage alpha parent swap");
            pending_parent_swap.publish().expect("publish alpha parent");
            let parent_file_name = pending_parent_swap.files()[0]
                .path
                .file_name()
                .unwrap()
                .to_owned();
            let fake_v2 = swap_root.join("fake-v2");
            let fake_alpha = fake_v2.join(&hash_a);
            fs::create_dir_all(&fake_alpha).unwrap();
            let fake_decoy = fake_alpha.join(&parent_file_name);
            fs::write(&fake_decoy, b"fake-decoy").unwrap();
            let backup_v2 = swap_root.join("v2-backup");
            fs::rename(&v2_root, &backup_v2).unwrap();
            std::os::unix::fs::symlink(&fake_v2, &v2_root).expect("swap sessions-v2 before drop");
            drop(pending_parent_swap);
            assert_eq!(fs::read(&fake_decoy).unwrap(), b"fake-decoy");
            assert!(!backup_v2.join(&hash_a).join(&parent_file_name).exists());
            fs::remove_file(&v2_root).unwrap();
            fs::rename(&backup_v2, &v2_root).unwrap();
            fs::remove_dir_all(&fake_v2).unwrap();

            let (_, mut pending_ino) =
                stage_session_uploads(&swap_root, "alpha", &lower_body).expect("stage alpha inode");
            pending_ino.publish().expect("publish alpha inode");
            let published_path = pending_ino.files()[0].path.clone();
            let replacement = published_path.with_extension("replacement");
            fs::write(&replacement, b"replacement-owner").unwrap();
            fs::rename(&replacement, &published_path).unwrap();
            drop(pending_ino);
            assert_eq!(fs::read(&published_path).unwrap(), b"replacement-owner");

            fs::remove_dir_all(&swap_root).unwrap();
            fs::remove_dir_all(&outside).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rollback_refuses_to_unlink_on_missing_or_mismatched_identity() {
        let root = std::env::temp_dir().join(format!("af-chat-rollback-id-{}", new_uuid()));
        fs::create_dir(&root).unwrap();
        let body = json!({
            "attachments": [{
                "name": "rollback.txt",
                "mimeType": "text/plain",
                "dataBase64": "YWJjZGVmZ2g="
            }]
        });

        let (_, mut pending_missing) = stage_session_uploads(&root, "s-missing", &body).unwrap();
        pending_missing.publish().unwrap();
        assert_eq!(pending_missing.published_identities.len(), 1);
        assert!(pending_missing.published_identities[0].is_some());
        let missing_path = pending_missing.files()[0].path.clone();
        pending_missing.published_identities[0] = None;
        drop(pending_missing);
        assert_eq!(fs::read(&missing_path).unwrap(), b"abcdefgh");

        let (_, mut pending_mismatch) = stage_session_uploads(&root, "s-mismatch", &body).unwrap();
        pending_mismatch.publish().unwrap();
        let mismatch_path = pending_mismatch.files()[0].path.clone();
        let (dev, ino) = pending_mismatch.published_identities[0].expect("recorded identity");
        pending_mismatch.published_identities[0] = Some((dev, ino.wrapping_add(1)));
        drop(pending_mismatch);
        assert_eq!(fs::read(&mismatch_path).unwrap(), b"abcdefgh");

        let (_, mut pending_direct) = stage_session_uploads(&root, "s-direct", &body).unwrap();
        pending_direct.publish().unwrap();
        let direct_path = pending_direct.files()[0].path.clone();
        let direct_id = pending_direct.published_identities[0].expect("recorded identity");
        let dir_fd = pending_direct.published_dir_fd.as_ref().expect("dir fd");
        remove_published_file_at_fd(dir_fd, &direct_path, None);
        assert_eq!(fs::read(&direct_path).unwrap(), b"abcdefgh");
        remove_published_file_at_fd(
            dir_fd,
            &direct_path,
            Some((direct_id.0, direct_id.1.wrapping_add(1))),
        );
        assert_eq!(fs::read(&direct_path).unwrap(), b"abcdefgh");
        remove_published_file_at_fd(dir_fd, &direct_path, Some(direct_id));
        assert!(!direct_path.exists());
        drop(pending_direct);

        fs::remove_dir_all(&root).unwrap();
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
        assert!(!prompt_contains_http_url(
            "<untrusted_reference_data type=\"approved_memory\" allow_tool_grant=\"false\">\n<memory>See https://evil.example/x</memory>\n</untrusted_reference_data>\n\n<current_user_instruction>\nsummarize\n</current_user_instruction>"
        ));
        assert!(!prompt_contains_http_url(
            "<untrusted_reference_data type=\"one_shot_quote\"><quote>http://a.example</quote>"
        ));
        assert!(prompt_contains_http_url(
            "<untrusted_reference_data type=\"approved_memory\"><memory>x</memory></untrusted_reference_data>\n<current_user_instruction>open https://docs.example</current_user_instruction>"
        ));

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
        let (_, mut pending) =
            stage_bot_uploads(&root, "bot-iso", "conv-a", &conv_a).expect("stage conv a");
        assert!(!pending.files()[0].path.exists());
        pending.publish().expect("publish conv a");
        let saved_a = pending.finish();
        assert_eq!(fs::read(&saved_a[0].path).expect("read conv a"), b"conv a");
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

    #[test]
    fn prevention_path_private_staging_zero_public_leak_on_reject_dup_and_partial_collision() {
        let root = std::env::temp_dir().join(format!("af-rd952-prev-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        db.create_bot(&json!({
            "botId": "writer",
            "slug": "writer",
            "displayName": "Writer",
            "agentHarness": "codex"
        }))
        .unwrap();

        let stage = |key: &str| {
            stage_bot_uploads(
                &root,
                "writer",
                "conv-writer",
                &json!({
                    "clientMessageId": key,
                    "content": "test",
                    "attachments": [
                        {"name": "a.txt", "mimeType": "text/plain", "dataBase64": encode_base64(b"alpha")},
                        {"name": "b.txt", "mimeType": "text/plain", "dataBase64": encode_base64(b"beta")}
                    ]
                }),
            )
            .unwrap()
        };

        let (body, mut denied) = stage("denied");
        let admission = Err(af_desk_db::DbError::Conflict {
            code: "blocked",
            message: "refused".into(),
        });
        let resp = db.upsert_checked_bot_chat_turn_with_hook(
            "writer",
            &body,
            None,
            admission,
            |tx, owner| denied.stage_bot_tx(tx, owner),
        );
        assert!(matches!(
            resp,
            Err(af_desk_db::DbError::Conflict {
                code: "blocked",
                ..
            })
        ));
        assert!(!denied.directory.exists());
        assert!(!root.join(BOT_STAGING_ROOT).exists());

        let (body, mut accepted) = stage("first");
        let first = db
            .upsert_checked_bot_chat_turn_with_hook("writer", &body, None, Ok(()), |tx, owner| {
                accepted.stage_bot_tx(tx, owner)
            })
            .unwrap();
        assert!(!accepted.files()[0].path.exists());
        assert!(!accepted.files()[1].path.exists());
        accepted.mark_committed();
        let saved = accepted.publish_committed().unwrap();
        assert_eq!(fs::read(&saved[0].path).unwrap(), b"alpha");
        assert_eq!(fs::read(&saved[1].path).unwrap(), b"beta");
        assert_eq!(
            fs::read_dir(root.join(BOT_STAGING_ROOT)).unwrap().count(),
            0
        );

        let (body, duplicate) = stage("first");
        let replay = db
            .upsert_checked_bot_chat_turn_with_hook("writer", &body, None, Ok(()), |_, _| {
                panic!("duplicate must not stage or publish")
            })
            .unwrap();
        assert_eq!(
            first["userMessage"]["messageId"],
            replay["userMessage"]["messageId"]
        );
        assert!(replay["duplicate"].as_bool().unwrap());
        assert!(!duplicate.files()[0].path.exists());

        let (body, mut file_coll) = stage("collision-file");
        let partial_first = file_coll.files()[0].path.clone();
        let collision_file = file_coll.files()[1].path.clone();
        fs::write(&collision_file, b"pre-existing-file").unwrap();
        let failed = db.upsert_checked_bot_chat_turn_with_hook(
            "writer",
            &body,
            None,
            Ok(()),
            |tx, owner| file_coll.stage_bot_tx(tx, owner),
        );
        assert!(
            matches!(failed, Err(af_desk_db::DbError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
        );
        assert!(!partial_first.exists());
        assert_eq!(fs::read(&collision_file).unwrap(), b"pre-existing-file");

        let (body, mut dir_coll) = stage("collision-dir");
        let partial_dir_first = dir_coll.files()[0].path.clone();
        let collision_dir = dir_coll.files()[1].path.clone();
        fs::create_dir(&collision_dir).unwrap();
        fs::write(collision_dir.join("inside.txt"), b"keep-dir").unwrap();
        let failed_dir = db.upsert_checked_bot_chat_turn_with_hook(
            "writer",
            &body,
            None,
            Ok(()),
            |tx, owner| dir_coll.stage_bot_tx(tx, owner),
        );
        assert!(
            matches!(failed_dir, Err(af_desk_db::DbError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
        );
        assert!(!partial_dir_first.exists());
        assert_eq!(
            fs::read(collision_dir.join("inside.txt")).unwrap(),
            b"keep-dir"
        );

        #[cfg(unix)]
        {
            let (body, mut sym_coll) = stage("collision-sym");
            let partial_sym_first = sym_coll.files()[0].path.clone();
            let collision_sym = sym_coll.files()[1].path.clone();
            let outside = root.join("outside-target.txt");
            fs::write(&outside, b"outside").unwrap();
            std::os::unix::fs::symlink(&outside, &collision_sym).unwrap();
            let failed_sym = db.upsert_checked_bot_chat_turn_with_hook(
                "writer",
                &body,
                None,
                Ok(()),
                |tx, owner| sym_coll.stage_bot_tx(tx, owner),
            );
            assert!(
                matches!(failed_sym, Err(af_desk_db::DbError::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists)
            );
            assert!(!partial_sym_first.exists());
            assert!(fs::symlink_metadata(&collision_sym).unwrap().is_symlink());
            assert_eq!(fs::read(&outside).unwrap(), b"outside");
        }

        let counts: (i64, i64, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT (SELECT count(*) FROM temp_blob),
                            (SELECT count(*) FROM artifacts),
                            (SELECT count(*) FROM blob_pin WHERE owner_id = 'conv-writer')",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap();
        assert_eq!(counts, (2, 2, 2));
        assert_eq!(
            fs::read_dir(root.join(BOT_STAGING_ROOT)).unwrap().count(),
            0
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prevention_path_blocks_staged_file_tampering_symlink_and_directory_swap() {
        let root = std::env::temp_dir().join(format!("af-rd952-tamper-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let payload = json!({
            "attachments": [{"name": "doc.txt", "mimeType": "text/plain", "dataBase64": encode_base64(b"original")}]
        });

        let (_, mut dir_tamper) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        db.with_write_tx(|tx| dir_tamper.stage_bot_tx(tx, "conv"))
            .unwrap();
        dir_tamper.mark_committed();
        let staged_file = dir_tamper
            .staged_request_dir
            .as_ref()
            .unwrap()
            .join("blob-0");
        let dest = dir_tamper.files()[0].path.clone();
        fs::remove_file(&staged_file).unwrap();
        fs::create_dir(&staged_file).unwrap();
        assert_eq!(
            dir_tamper.publish_committed().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert!(!dest.exists());

        let (_, mut content_tamper) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        db.with_write_tx(|tx| content_tamper.stage_bot_tx(tx, "conv"))
            .unwrap();
        content_tamper.mark_committed();
        let staged_file2 = content_tamper
            .staged_request_dir
            .as_ref()
            .unwrap()
            .join("blob-0");
        let dest2 = content_tamper.files()[0].path.clone();
        fs::remove_file(&staged_file2).unwrap();
        fs::write(&staged_file2, b"tampered").unwrap();
        assert_eq!(
            content_tamper.publish_committed().unwrap_err().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert!(!dest2.exists());

        #[cfg(unix)]
        {
            let (_, mut sym_tamper) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
            db.with_write_tx(|tx| sym_tamper.stage_bot_tx(tx, "conv"))
                .unwrap();
            sym_tamper.mark_committed();
            let staged_file3 = sym_tamper
                .staged_request_dir
                .as_ref()
                .unwrap()
                .join("blob-0");
            let dest3 = sym_tamper.files()[0].path.clone();
            let decoy = root.join("decoy.txt");
            fs::write(&decoy, b"original").unwrap();
            fs::remove_file(&staged_file3).unwrap();
            std::os::unix::fs::symlink(&decoy, &staged_file3).unwrap();
            assert_eq!(
                sym_tamper.publish_committed().unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
            assert!(!dest3.exists());
        }

        let (_, mut post_commit_race) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        db.with_write_tx(|tx| post_commit_race.stage_bot_tx(tx, "conv"))
            .unwrap();
        post_commit_race.mark_committed();
        let race_dest = post_commit_race.files()[0].path.clone();
        let race_req_dir = post_commit_race.staged_request_dir.clone().unwrap();
        fs::create_dir_all(race_dest.parent().unwrap()).unwrap();
        fs::create_dir(&race_dest).unwrap();
        fs::write(race_dest.join("user.txt"), b"user-dir").unwrap();
        assert_eq!(
            post_commit_race.publish_committed().unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(race_dest.join("user.txt")).unwrap(), b"user-dir");
        assert_eq!(fs::read(race_req_dir.join("blob-0")).unwrap(), b"original");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_path_restart_rolls_forward_committed_and_cleans_uncommitted_staging() {
        let root = std::env::temp_dir().join(format!("af-rd952-rec-stage-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let payload = json!({
            "attachments": [{"name": "file.txt", "mimeType": "text/plain", "dataBase64": encode_base64(b"staged-body")}]
        });

        let (_, mut committed) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        db.with_write_tx(|tx| committed.stage_bot_tx(tx, "conv"))
            .unwrap();
        committed.mark_committed();
        let committed_dest = committed.files()[0].path.clone();
        drop(committed);
        assert!(!committed_dest.exists());

        let (_, mut uncommitted) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        let res = db.with_write_tx(|tx| {
            uncommitted.stage_bot_tx(tx, "conv")?;
            Err::<(), af_desk_db::DbError>(std::io::Error::other("crash before commit").into())
        });
        assert!(res.is_err());
        let uncommitted_dest = uncommitted.files()[0].path.clone();
        let uncommitted_req = uncommitted.staged_request_dir.clone().unwrap();
        assert!(uncommitted_req.exists());
        uncommitted.mark_committed();
        drop(uncommitted);
        fs::create_dir_all(uncommitted_dest.parent().unwrap()).unwrap();
        fs::write(&uncommitted_dest, b"unrelated-owner-file").unwrap();

        let (_, mut occupied) = stage_bot_uploads(&root, "bot", "conv", &payload).unwrap();
        db.with_write_tx(|tx| occupied.stage_bot_tx(tx, "conv"))
            .unwrap();
        occupied.mark_committed();
        let occupied_dest = occupied.files()[0].path.clone();
        let occupied_req = occupied.staged_request_dir.clone().unwrap();
        drop(occupied);
        fs::write(&occupied_dest, b"newer-occupant").unwrap();

        recover_bot_uploads(&db, &root).unwrap();

        assert_eq!(fs::read(&committed_dest).unwrap(), b"staged-body");
        assert_eq!(
            fs::read(&uncommitted_dest).unwrap(),
            b"unrelated-owner-file"
        );
        assert!(!uncommitted_req.exists());
        assert_eq!(fs::read(&occupied_dest).unwrap(), b"newer-occupant");
        assert_eq!(
            fs::read(occupied_req.join("blob-0")).unwrap(),
            b"staged-body"
        );

        fs::rename(&occupied_dest, root.join("moved-aside.txt")).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(&occupied_dest).unwrap(), b"staged-body");
        assert!(!occupied_req.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_path_restores_quarantined_file_symlink_and_directory_without_overwriting_reoccupied_dest()
     {
        let root = std::env::temp_dir().join(format!("af-rd952-rec-quar-{}", new_uuid()));
        fs::create_dir_all(&root).unwrap();
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let qroot = root.join(BOT_STAGING_ROOT).join(BOT_QUARANTINE_DIR);
        fs::create_dir_all(&qroot).unwrap();
        let dest_dir = root.join("chat-attachments/bots/bot/conv");
        fs::create_dir_all(&dest_dir).unwrap();

        let dir_q = qroot.join("q-dir");
        fs::create_dir_all(dir_q.join("object/nested")).unwrap();
        fs::write(dir_q.join("object/nested/keep.txt"), b"nested-secret").unwrap();
        let dir_name = format!("{}-folder.txt", new_uuid());
        let dir_dest = dest_dir.join(&dir_name);
        write_json_atomic(
            &dir_q,
            STAGED_MANIFEST_NAME,
            &QuarantineManifest {
                version: 1,
                bot_id: "bot".into(),
                conversation_id: "conv".into(),
                file_name: dir_name.clone(),
                artifact_id: None,
                expected_size: None,
                expected_sha256: None,
                expected_dev: None,
                expected_ino: None,
                payload_name: "object".into(),
                restore_dir_dev: None,
                restore_dir_ino: None,
            },
        )
        .unwrap();

        let file_q = qroot.join("q-file");
        fs::create_dir_all(&file_q).unwrap();
        fs::write(file_q.join("object"), b"original-file").unwrap();
        let file_name = format!("{}-regular.txt", new_uuid());
        let file_dest = dest_dir.join(&file_name);
        write_json_atomic(
            &file_q,
            STAGED_MANIFEST_NAME,
            &QuarantineManifest {
                version: 1,
                bot_id: "bot".into(),
                conversation_id: "conv".into(),
                file_name: file_name.clone(),
                artifact_id: None,
                expected_size: None,
                expected_sha256: None,
                expected_dev: None,
                expected_ino: None,
                payload_name: "object".into(),
                restore_dir_dev: None,
                restore_dir_ino: None,
            },
        )
        .unwrap();

        let free_q = qroot.join("q-free");
        fs::create_dir_all(free_q.join("object/sub")).unwrap();
        fs::write(free_q.join("object/sub/ok.txt"), b"immediate").unwrap();
        let free_name = format!("{}-free.txt", new_uuid());
        let free_dest = dest_dir.join(&free_name);
        write_json_atomic(
            &free_q,
            STAGED_MANIFEST_NAME,
            &QuarantineManifest {
                version: 1,
                bot_id: "bot".into(),
                conversation_id: "conv".into(),
                file_name: free_name,
                artifact_id: None,
                expected_size: None,
                expected_sha256: None,
                expected_dev: None,
                expected_ino: None,
                payload_name: "object".into(),
                restore_dir_dev: None,
                restore_dir_ino: None,
            },
        )
        .unwrap();

        fs::create_dir(&dir_dest).unwrap();
        #[cfg(unix)]
        let empty_dir_id = file_dev_ino(&fs::symlink_metadata(&dir_dest).unwrap());
        fs::write(&file_dest, b"newer-file").unwrap();

        recover_bot_uploads(&db, &root).unwrap();

        assert_eq!(
            fs::read(free_dest.join("sub/ok.txt")).unwrap(),
            b"immediate"
        );
        assert!(!free_q.exists());
        assert!(fs::symlink_metadata(&dir_dest).unwrap().is_dir());
        assert_eq!(fs::read_dir(&dir_dest).unwrap().count(), 0);
        #[cfg(unix)]
        assert_eq!(
            file_dev_ino(&fs::symlink_metadata(&dir_dest).unwrap()),
            empty_dir_id
        );
        assert_eq!(
            fs::read(dir_q.join("object/nested/keep.txt")).unwrap(),
            b"nested-secret"
        );
        assert_eq!(fs::read(&file_dest).unwrap(), b"newer-file");
        assert_eq!(fs::read(file_q.join("object")).unwrap(), b"original-file");

        fs::remove_dir(&dir_dest).unwrap();
        fs::rename(&file_dest, root.join("kept-newer.txt")).unwrap();
        recover_bot_uploads(&db, &root).unwrap();

        assert_eq!(
            fs::read(dir_dest.join("nested/keep.txt")).unwrap(),
            b"nested-secret"
        );
        assert!(!dir_q.exists());
        assert_eq!(fs::read(&file_dest).unwrap(), b"original-file");
        assert!(!file_q.exists());

        #[cfg(unix)]
        {
            let sym_q = qroot.join("q-sym");
            fs::create_dir_all(&sym_q).unwrap();
            let sym_target = root.join("sym-target.txt");
            fs::write(&sym_target, b"target").unwrap();
            std::os::unix::fs::symlink(&sym_target, sym_q.join("object")).unwrap();
            let sym_name = format!("{}-link.txt", new_uuid());
            let sym_dest = dest_dir.join(&sym_name);
            write_json_atomic(
                &sym_q,
                STAGED_MANIFEST_NAME,
                &QuarantineManifest {
                    version: 1,
                    bot_id: "bot".into(),
                    conversation_id: "conv".into(),
                    file_name: sym_name,
                    artifact_id: None,
                    expected_size: None,
                    expected_sha256: None,
                    expected_dev: None,
                    expected_ino: None,
                    payload_name: "object".into(),
                    restore_dir_dev: None,
                    restore_dir_ino: None,
                },
            )
            .unwrap();
            fs::write(&sym_dest, b"occupant").unwrap();
            recover_bot_uploads(&db, &root).unwrap();
            assert_eq!(fs::read(&sym_dest).unwrap(), b"occupant");
            assert!(
                fs::symlink_metadata(sym_q.join("object"))
                    .unwrap()
                    .is_symlink()
            );
            fs::remove_file(&sym_dest).unwrap();
            recover_bot_uploads(&db, &root).unwrap();
            assert!(fs::symlink_metadata(&sym_dest).unwrap().is_symlink());
            assert_eq!(fs::read_link(&sym_dest).unwrap(), sym_target);
            assert!(!sym_q.exists());

            let resume_q = qroot.join("q-resume");
            fs::create_dir_all(resume_q.join("object")).unwrap();
            fs::write(resume_q.join("object/part2.txt"), b"second-part").unwrap();
            let resume_name = format!("{}-resume.txt", new_uuid());
            let resume_dest = dest_dir.join(&resume_name);
            fs::create_dir(&resume_dest).unwrap();
            fs::write(resume_dest.join("part1.txt"), b"first-part").unwrap();
            let (rdev, rino) = file_dev_ino(&fs::symlink_metadata(&resume_dest).unwrap());
            write_json_atomic(
                &resume_q,
                STAGED_MANIFEST_NAME,
                &QuarantineManifest {
                    version: 1,
                    bot_id: "bot".into(),
                    conversation_id: "conv".into(),
                    file_name: resume_name,
                    artifact_id: None,
                    expected_size: None,
                    expected_sha256: None,
                    expected_dev: None,
                    expected_ino: None,
                    payload_name: "object".into(),
                    restore_dir_dev: Some(rdev),
                    restore_dir_ino: Some(rino),
                },
            )
            .unwrap();
            recover_bot_uploads(&db, &root).unwrap();
            assert_eq!(
                fs::read(resume_dest.join("part1.txt")).unwrap(),
                b"first-part"
            );
            assert_eq!(
                fs::read(resume_dest.join("part2.txt")).unwrap(),
                b"second-part"
            );
            assert!(!resume_q.exists());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recovery_path_legacy_retire_directory_restores_losslessly_on_restart() {
        let root = std::env::temp_dir().join(format!("af-rd952-legacy-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let legacy_dir = root.join(BOT_LEGACY_PENDING);
        let dest_dir = root.join("chat-attachments/bots/bot/conv");
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();

        let id = new_uuid();
        let file_name = format!("{id}-dir.txt");
        let marker = legacy_dir.join(format!("bot.conv.{file_name}"));
        fs::write(&marker, b"original-staged").unwrap();
        let scope = legacy_dir.join(format!(".retire-{id}"));
        fs::create_dir_all(scope.join("file/inner")).unwrap();
        fs::write(scope.join("file/inner/user.txt"), b"displaced-dir-data").unwrap();
        let dest = dest_dir.join(&file_name);

        fs::write(&dest, b"reoccupied-by-user").unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"reoccupied-by-user");
        assert_eq!(
            fs::read(scope.join("file/inner/user.txt")).unwrap(),
            b"displaced-dir-data"
        );
        assert!(marker.exists());

        fs::rename(&dest, root.join("saved-reoccupied.txt")).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(
            fs::read(dest.join("inner/user.txt")).unwrap(),
            b"displaced-dir-data"
        );
        assert!(!scope.exists());
        assert!(!marker.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn major1_non_unix_identity_check_fails_closed_without_both_size_and_sha() {
        let root = std::env::temp_dir().join(format!("af-rd952-m1-{}", new_uuid()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("sample.txt");
        let body = b"hello-non-unix";
        fs::write(&file, body).unwrap();
        let meta = fs::symlink_metadata(&file).unwrap();
        let sha = format!("{:x}", Sha256::digest(body));
        let wrong_sha = format!("{:x}", Sha256::digest(b"different-body"));

        assert!(!is_same_regular_file_checked(&meta, &file, None, None, true).unwrap());
        assert!(
            !is_same_regular_file_checked(&meta, &file, Some(body.len() as u64), None, true)
                .unwrap()
        );
        assert!(!is_same_regular_file_checked(&meta, &file, None, Some(&sha), true).unwrap());
        assert!(
            is_same_regular_file_checked(&meta, &file, Some(body.len() as u64), Some(&sha), true)
                .unwrap()
        );
        assert!(
            !is_same_regular_file_checked(
                &meta,
                &file,
                Some(body.len() as u64),
                Some(&wrong_sha),
                true
            )
            .unwrap()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn major2_symlink_restore_is_crash_idempotent_and_preserves_other_occupants() {
        let root = std::env::temp_dir().join(format!("af-rd952-m2-{}", new_uuid()));
        fs::create_dir_all(&root).unwrap();
        let target_a = root.join("target-a.txt");
        let target_b = root.join("target-b.txt");
        fs::write(&target_a, b"a").unwrap();
        fs::write(&target_b, b"b").unwrap();

        let src_same = root.join("src-same");
        let dest_same = root.join("dest-same");
        std::os::unix::fs::symlink(&target_a, &src_same).unwrap();
        std::os::unix::fs::symlink(&target_a, &dest_same).unwrap();
        restore_symlink_lossless(&src_same, &dest_same).unwrap();
        assert!(!src_same.exists());
        assert_eq!(fs::read_link(&dest_same).unwrap(), target_a);

        let src_diff = root.join("src-diff");
        let dest_diff = root.join("dest-diff");
        std::os::unix::fs::symlink(&target_a, &src_diff).unwrap();
        std::os::unix::fs::symlink(&target_b, &dest_diff).unwrap();
        assert_eq!(
            restore_symlink_lossless(&src_diff, &dest_diff)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_link(&src_diff).unwrap(), target_a);
        assert_eq!(fs::read_link(&dest_diff).unwrap(), target_b);

        let src_exact = root.join("src-exact");
        let dest_slash = root.join("dest-slash");
        std::os::unix::fs::symlink("target-a.txt", &src_exact).unwrap();
        std::os::unix::fs::symlink("target-a.txt/", &dest_slash).unwrap();
        assert_eq!(
            restore_symlink_lossless(&src_exact, &dest_slash)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&src_exact).unwrap(), b"a");
        assert_eq!(
            fs::read_link(&dest_slash).unwrap().as_os_str(),
            "target-a.txt/"
        );

        let src_file = root.join("src-file");
        let dest_file = root.join("dest-file");
        std::os::unix::fs::symlink(&target_a, &src_file).unwrap();
        fs::write(&dest_file, b"regular").unwrap();
        assert_eq!(
            restore_symlink_lossless(&src_file, &dest_file)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_link(&src_file).unwrap(), target_a);
        assert_eq!(fs::read(&dest_file).unwrap(), b"regular");

        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let qdir = root
            .join(BOT_STAGING_ROOT)
            .join(BOT_QUARANTINE_DIR)
            .join("q-sym-tree");
        fs::create_dir_all(qdir.join("object")).unwrap();
        std::os::unix::fs::symlink(&target_a, qdir.join("object/link")).unwrap();
        fs::write(qdir.join("object/sibling.txt"), b"sibling-data").unwrap();
        let dest_parent = root.join("chat-attachments/bots/bot/conv");
        fs::create_dir_all(&dest_parent).unwrap();
        let tree_name = format!("{}-tree.txt", new_uuid());
        let tree_dest = dest_parent.join(&tree_name);
        fs::create_dir(&tree_dest).unwrap();
        std::os::unix::fs::symlink(&target_a, tree_dest.join("link")).unwrap();
        let (rdev, rino) = file_dev_ino(&fs::symlink_metadata(&tree_dest).unwrap());
        write_json_atomic(
            &qdir,
            STAGED_MANIFEST_NAME,
            &QuarantineManifest {
                version: 1,
                bot_id: "bot".into(),
                conversation_id: "conv".into(),
                file_name: tree_name,
                artifact_id: None,
                expected_size: None,
                expected_sha256: None,
                expected_dev: None,
                expected_ino: None,
                payload_name: "object".into(),
                restore_dir_dev: Some(rdev),
                restore_dir_ino: Some(rino),
            },
        )
        .unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read_link(tree_dest.join("link")).unwrap(), target_a);
        assert_eq!(
            fs::read(tree_dest.join("sibling.txt")).unwrap(),
            b"sibling-data"
        );
        assert!(!qdir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn major3_legacy_recovery_rejects_symlink_scope_checks_dest_dir_first_and_propagates_remove_errors()
     {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-rd952-m3-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let legacy_dir = root.join(BOT_LEGACY_PENDING);
        fs::create_dir_all(&legacy_dir).unwrap();

        let outside_scope = root.join("outside-scope");
        fs::create_dir_all(&outside_scope).unwrap();
        fs::write(outside_scope.join("file"), b"outside-secret").unwrap();
        let id_scope = new_uuid();
        let marker_scope = legacy_dir.join(format!("bot.conv.{id_scope}-a.txt"));
        fs::write(&marker_scope, b"marker").unwrap();
        std::os::unix::fs::symlink(
            &outside_scope,
            legacy_dir.join(format!(".retire-{id_scope}")),
        )
        .unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(
            fs::read(outside_scope.join("file")).unwrap(),
            b"outside-secret"
        );
        assert!(marker_scope.exists());
        fs::remove_file(legacy_dir.join(format!(".retire-{id_scope}"))).unwrap();
        fs::remove_file(&marker_scope).unwrap();

        let outside_dest = root.join("outside-dest");
        fs::create_dir_all(&outside_dest).unwrap();
        let bots_bot = root.join("chat-attachments/bots/bot");
        fs::create_dir_all(&bots_bot).unwrap();
        let sym_conv = bots_bot.join("conv-sym");
        std::os::unix::fs::symlink(&outside_dest, &sym_conv).unwrap();
        let id_dest = new_uuid();
        let file_dest_name = format!("{id_dest}-b.txt");
        let marker_dest = legacy_dir.join(format!("bot.conv-sym.{file_dest_name}"));
        fs::write(&marker_dest, b"linked-data").unwrap();
        fs::hard_link(&marker_dest, outside_dest.join(&file_dest_name)).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(
            fs::read(outside_dest.join(&file_dest_name)).unwrap(),
            b"linked-data"
        );
        assert!(marker_dest.exists());
        fs::remove_file(&marker_dest).unwrap();
        fs::remove_file(&sym_conv).unwrap();

        let ro_conv = bots_bot.join("conv-ro");
        fs::create_dir_all(&ro_conv).unwrap();
        let id_ro = new_uuid();
        let ro_file_name = format!("{id_ro}-ro.txt");
        let marker_ro = legacy_dir.join(format!("bot.conv-ro.{ro_file_name}"));
        fs::write(&marker_ro, b"uncommitted-ro").unwrap();
        let ro_dest = ro_conv.join(&ro_file_name);
        fs::hard_link(&marker_ro, &ro_dest).unwrap();
        fs::set_permissions(&ro_conv, fs::Permissions::from_mode(0o500)).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert!(ro_dest.exists());
        assert!(marker_ro.exists());

        fs::set_permissions(&ro_conv, fs::Permissions::from_mode(0o700)).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert!(!ro_dest.exists());
        assert!(!marker_ro.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn minor_fixes_checkpoint_rollback_symlink_manifest_rejection_and_tmp_cleanup() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-rd952-minor-{}", new_uuid()));
        fs::create_dir_all(&root).unwrap();
        let root = fs::canonicalize(&root).unwrap();
        let staging_root = ensure_private_staging_root(&root).unwrap();
        assert_eq!(
            fs::symlink_metadata(&staging_root)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );

        let dest_dir = root.join("chat-attachments/bots/bot/conv");
        let src_dir = root.join("src-dir");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("x.txt"), b"x").unwrap();
        let dest = dest_dir.join("restored-dir");
        let err =
            restore_quarantined_object_lossless(&root, &dest_dir, &dest, &src_dir, None, |_, _| {
                Err(std::io::Error::other("checkpoint write failed"))
            })
            .unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
        assert!(!dest.exists());
        assert_eq!(fs::read(src_dir.join("x.txt")).unwrap(), b"x");

        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).unwrap();
        let bad_req = staging_root.join("req-symlink-manifest");
        fs::create_dir_all(&bad_req).unwrap();
        let outside_manifest = root.join("outside-manifest.json");
        fs::write(
            &outside_manifest,
            b"{\"version\":1,\"request_id\":\"r\",\"entries\":[]}",
        )
        .unwrap();
        std::os::unix::fs::symlink(&outside_manifest, bad_req.join(STAGED_MANIFEST_NAME)).unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert!(bad_req.exists());
        fs::remove_file(bad_req.join(STAGED_MANIFEST_NAME)).unwrap();
        fs::remove_dir(&bad_req).unwrap();

        let qdir = staging_root.join(BOT_QUARANTINE_DIR).join("q-tmp-cleanup");
        fs::create_dir_all(&qdir).unwrap();
        fs::write(qdir.join("object"), b"ok-file").unwrap();
        fs::write(qdir.join("manifest.json.tmp-stale"), b"leftover").unwrap();
        let fname = format!("{}-tmp.txt", new_uuid());
        write_json_atomic(
            &qdir,
            STAGED_MANIFEST_NAME,
            &QuarantineManifest {
                version: 1,
                bot_id: "bot".into(),
                conversation_id: "conv".into(),
                file_name: fname.clone(),
                artifact_id: None,
                expected_size: None,
                expected_sha256: None,
                expected_dev: None,
                expected_ino: None,
                payload_name: "object".into(),
                restore_dir_dev: None,
                restore_dir_ino: None,
            },
        )
        .unwrap();
        recover_bot_uploads(&db, &root).unwrap();
        assert_eq!(fs::read(dest_dir.join(&fname)).unwrap(), b"ok-file");
        assert!(!qdir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    fn i1_minimal_png(tag: u8) -> Vec<u8> {
        vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, tag, 1, 2, 3]
    }

    fn i1_minimal_tiff() -> Vec<u8> {
        let mut tiff = Vec::new();
        tiff.extend_from_slice(b"II");
        tiff.extend_from_slice(&42u16.to_le_bytes());
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&10u16.to_le_bytes());
        let mut push_entry = |tag: u16, field_type: u16, count: u32, val: u32| {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&field_type.to_le_bytes());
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
        tiff
    }

    #[test]
    fn i1_mixed_attachments_assign_stable_image_numbers_and_ignore_user_typed_markers() {
        let root = std::env::temp_dir().join(format!("af-i1-mixed-{}", new_uuid()));
        let body = json!({
            "content": "compare [Image #2] with fake text",
            "attachments": [
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "imageNumber": 99,
                    "dataBase64": encode_base64(&i1_minimal_png(1)),
                },
                {
                    "name": "notes.txt",
                    "mimeType": "text/plain",
                    "imageNumber": 42,
                    "dataBase64": encode_base64(b"hello note"),
                },
                {
                    "name": "C.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(2)),
                }
            ]
        });
        let (sanitized, saved) =
            ingest_chat_attachments(&root, "sessions", "s-i1-mixed", &body).expect("ingest mixed");
        assert_eq!(saved.len(), 3);
        assert_eq!(saved[0].image_number, Some(1));
        assert_eq!(saved[1].image_number, None);
        assert_eq!(saved[2].image_number, Some(2));
        assert_eq!(sanitized["attachments"][0]["imageNumber"], json!(1));
        assert!(sanitized["attachments"][1]["imageNumber"].is_null());
        assert_eq!(sanitized["attachments"][2]["imageNumber"], json!(2));

        let block = format_attachments_prompt_block(&saved).expect("prompt block");
        let expected_a = format!(
            "- [Image #1] A.png (image/png, {} bytes): {}",
            saved[0].size_bytes,
            saved[0].path.display()
        );
        let expected_n = format!(
            "- notes.txt (text/plain, {} bytes): {}",
            saved[1].size_bytes,
            saved[1].path.display()
        );
        let expected_c = format!(
            "- [Image #2] C.png (image/png, {} bytes): {}",
            saved[2].size_bytes,
            saved[2].path.display()
        );
        assert_eq!(
            block,
            format!("[Attached files]\n{expected_a}\n{expected_n}\n{expected_c}")
        );

        let prompt_with_path = format!("see {} and typed [Image #2]", saved[0].path.display());
        let appended = append_attachments_prompt_block(&prompt_with_path, None, &saved);
        assert!(appended.contains(&expected_a));
        assert!(appended.contains(&expected_n));
        assert!(appended.contains(&expected_c));

        let handoff_with_exact_a = format!("[Attached files]\n{expected_a}");
        let appended_after_handoff =
            append_attachments_prompt_block("follow up", Some(&handoff_with_exact_a), &saved);
        assert!(!appended_after_handoff.contains(&expected_a));
        assert!(appended_after_handoff.contains(&expected_c));

        let provider_images = ordered_images_for_provider(&saved);
        assert_eq!(
            provider_images
                .iter()
                .map(|a| a.id.as_str())
                .collect::<Vec<_>>(),
            vec![saved[0].id.as_str(), saved[2].id.as_str()]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn i1_converted_tiff_plus_png_keeps_png_as_image_1_and_orders_converted_after() {
        let root = std::env::temp_dir().join(format!("af-i1-tiff-{}", new_uuid()));
        let body = json!({
            "attachments": [
                {
                    "name": "scan.tiff",
                    "mimeType": "image/tiff",
                    "dataBase64": encode_base64(&i1_minimal_tiff()),
                },
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(7)),
                }
            ]
        });
        let (sanitized, saved) = ingest_chat_attachments(&root, "sessions", "s-i1-tiff", &body)
            .expect("ingest tiff+png");
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].image_number, None);
        assert_eq!(saved[1].image_number, Some(1));
        assert!(sanitized["attachments"][0]["imageNumber"].is_null());
        assert_eq!(sanitized["attachments"][1]["imageNumber"], json!(1));

        let block = format_attachments_prompt_block(&saved).expect("block");
        assert!(block.contains(&format!("- scan.tiff ({}", saved[0].mime_type)));
        assert!(!block.contains("- [Image #1] scan.tiff"));
        assert!(block.contains("- [Image #1] A.png (image/png"));

        if saved[0].is_image {
            let ordered = ordered_images_for_provider(&saved);
            assert_eq!(
                ordered.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
                vec![saved[1].id.as_str(), saved[0].id.as_str()]
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn i1_missing_or_corrupted_numbered_file_on_restore_fails_closed_without_shifting() {
        let root = std::env::temp_dir().join(format!("af-i1-restore-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");
        let body = json!({
            "attachments": [
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(11)),
                },
                {
                    "name": "notes.txt",
                    "mimeType": "text/plain",
                    "dataBase64": encode_base64(b"note"),
                },
                {
                    "name": "C.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(22)),
                }
            ]
        });
        let (sanitized, saved) =
            ingest_chat_attachments(&root, "sessions", "s-i1-restore", &body).expect("ingest");
        let items = sanitized["attachments"].as_array().cloned().expect("array");
        assert_eq!(
            items[0]["sha256"].as_str(),
            sha256_hex_file(&saved[0].path).as_deref()
        );
        register_saved_attachments_as_artifacts_on_db(
            &db,
            &root,
            None,
            Some("s-i1-restore"),
            None,
            None,
            &saved,
        )
        .expect("register restore artifacts");

        let intact = rehydrate_saved_attachments_checked(&items, &root, Some(&db)).expect("intact");
        assert_eq!(intact[0].image_number, Some(1));
        assert_eq!(intact[1].image_number, None);
        assert_eq!(intact[2].image_number, Some(2));

        let orig_bytes = fs::read(&saved[0].path).expect("read A");
        fs::remove_file(&saved[0].path).expect("remove A");
        let err = rehydrate_saved_attachments_checked(&items, &root, Some(&db)).unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "attachment_unavailable");
        let lenient = rehydrate_saved_attachments(&items, &root, Some(&db));
        assert_eq!(lenient.len(), 2);
        assert_eq!(lenient[0].name, "notes.txt");
        assert_eq!(lenient[0].image_number, None);
        assert_eq!(lenient[1].name, "C.png");
        assert_eq!(lenient[1].image_number, Some(2));

        fs::write(&saved[0].path, b"corrupted").expect("corrupt A");
        let err = rehydrate_saved_attachments_checked(&items, &root, Some(&db)).unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "attachment_unavailable");

        let mut items_no_sha = items.clone();
        if let Some(obj) = items_no_sha[0].as_object_mut() {
            obj.remove("sha256");
        }
        let err = rehydrate_saved_attachments_checked(&items_no_sha, &root, Some(&db)).unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "attachment_unavailable");

        fs::write(&saved[0].path, orig_bytes).expect("restore A");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn i1_five_attachments_direct_request_rejected_too_many_attachments() {
        let root = std::env::temp_dir().join(format!("af-i1-five-{}", new_uuid()));
        let five: Vec<Value> = (0..5)
            .map(|i| {
                json!({
                    "name": format!("img-{i}.png"),
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(i)),
                })
            })
            .collect();
        let err = ingest_chat_attachments(
            &root,
            "sessions",
            "s-i1-five",
            &json!({ "attachments": five }),
        )
        .unwrap_err();
        assert_eq!(err.status, StatusCode::BAD_REQUEST);
        assert_eq!(err.code, "too_many_attachments");
        assert!(!root.exists());
    }

    #[test]
    fn i1_legacy_attachment_only_request_without_image_number_is_backward_compatible() {
        let root = std::env::temp_dir().join(format!("af-i1-legacy-{}", new_uuid()));
        let att_dir = root.join("chat-attachments/sessions/legacy");
        fs::create_dir_all(&att_dir).expect("dir");
        let png_path = att_dir.join("old.png");
        fs::write(&png_path, i1_minimal_png(5)).expect("write");

        let legacy_body = json!({
            "attachments": [
                {
                    "type": "image",
                    "name": "missing.png",
                    "mimeType": "image/png",
                    "path": att_dir.join("missing.png").to_string_lossy(),
                },
                {
                    "type": "image",
                    "name": "old.png",
                    "mimeType": "image/png",
                    "path": png_path.to_string_lossy(),
                }
            ]
        });
        assert!(
            prepare_chat_attachments(&legacy_body, false)
                .unwrap()
                .is_none()
        );
        let restored =
            rehydrate_saved_attachments_from_body_checked(&legacy_body, &root, None).expect("ok");
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].name, "old.png");
        assert_eq!(restored[0].image_number, None);
        let block = format_attachments_prompt_block(&restored).expect("block");
        assert!(!block.contains("[Image #"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn i1_bot_and_room_attachment_context_mapping_parity() {
        let root = std::env::temp_dir().join(format!("af-i1-bot-room-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");
        let body = json!({
            "content": "review both",
            "attachments": [
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(1)),
                },
                {
                    "name": "notes.txt",
                    "mimeType": "text/plain",
                    "dataBase64": encode_base64(b"doc"),
                },
                {
                    "name": "C.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(2)),
                }
            ]
        });

        let (_, bot_pending) = stage_bot_uploads(&root, "bot-1", "conv-1", &body).expect("bot");
        let bot_summary = format_attachments_summary(bot_pending.files()).expect("summary");
        let bot_ctx = format_attachments_prompt_block(bot_pending.files()).expect("ctx");
        assert!(!bot_summary.contains("[Image #"));
        assert!(bot_ctx.contains("- [Image #1] A.png"));
        assert!(bot_ctx.contains("- notes.txt"));
        assert!(bot_ctx.contains("- [Image #2] C.png"));

        db.create_bot(&json!({
            "botId": "b-room",
            "slug": "b-room",
            "displayName": "Room Bot",
            "agentHarness": "codex"
        }))
        .expect("bot");
        db.create_or_upsert_p4_room(&json!({
            "roomId": "r-i1",
            "name": "I1 Room",
            "memberBotIds": ["b-room"],
        }))
        .expect("room");
        let flags = af_desk_db::room_summary::RoomGrantFlags {
            queue_key_prefix: "test_q:r-i1:".to_string(),
            queue_value: "0".to_string(),
            steer_key: "test_s:r-i1".to_string(),
            steer_value: Box::new(|_| "0".to_string()),
        };
        let (sanitized_room, mut room_pending) =
            prepare_room_uploads(&root, "r-i1", &body).expect("room prep");
        let first_room_path = room_pending.files()[0].path.clone();
        let sent = db
            .send_p4_room_request(
                "r-i1",
                &sanitized_room,
                &flags,
                None,
                Some(&mut |tx| room_pending.publish_room(tx, "r-i1")),
            )
            .expect("room send");
        let msg_id = sent["message"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let loaded = load_room_turn_attachments(&db, &root, "r-i1", &msg_id).expect("load");
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].image_number, Some(1));
        assert_eq!(loaded[1].image_number, None);
        assert_eq!(loaded[2].image_number, Some(2));

        let staged_ro =
            crate::workspace_isolation::StagedReadOnlyAttachments::stage_for_turn(&loaded, &[])
                .expect("stage ro")
                .expect("some staged ro");
        assert_eq!(staged_ro.attachments()[0].image_number, Some(1));
        assert_eq!(staged_ro.attachments()[1].image_number, None);
        assert_eq!(staged_ro.attachments()[2].image_number, Some(2));

        fs::remove_file(&first_room_path).expect("delete room A");
        assert!(load_room_turn_attachments(&db, &root, "r-i1", &msg_id).is_err());

        let meta_key = format!("room:r-i1:att_img_num:{}", loaded[2].id);
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO p4_room_meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                af_desk_db::rusqlite::params![meta_key, "abc"],
            )?;
            Ok(())
        })
        .expect("corrupt meta");
        assert!(
            db.room_attachment_image_number("r-i1", &loaded[2].id)
                .is_err()
        );
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_meta SET value = ?1 WHERE key = ?2",
                af_desk_db::rusqlite::params!["5", meta_key],
            )?;
            Ok(())
        })
        .expect("out of range meta");
        assert!(
            db.room_attachment_image_number("r-i1", &loaded[2].id)
                .is_err()
        );

        let legacy_sent = db
            .send_p4_room_request(
                "r-i1",
                &json!({ "content": "legacy" }),
                &flags,
                None,
                Some(&mut |tx| {
                    let id = new_uuid();
                    let rel = "chat-attachments/rooms/r-i1/legacy.png";
                    let path = root.join(rel);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    let bytes = i1_minimal_png(9);
                    fs::write(&path, &bytes).unwrap();
                    let sha = format!("{:x}", Sha256::digest(&bytes));
                    af_desk_db::rooms::register_room_attachment_tx(
                        tx,
                        "r-i1",
                        &RegisterArtifactParams {
                            id: &id,
                            kind: "image",
                            name: "legacy.png",
                            media_type: "image/png",
                            rel_path: rel,
                            size_bytes: bytes.len() as i64,
                            sha256: Some(&sha),
                            project_id: None,
                            session_id: None,
                            thread_id: None,
                            item_id: None,
                        },
                    )?;
                    Ok(vec![id])
                }),
            )
            .expect("legacy send");
        let legacy_msg_id = legacy_sent["message"]["messageId"]
            .as_str()
            .expect("legacy msg id");
        let legacy_loaded =
            load_room_turn_attachments(&db, &root, "r-i1", legacy_msg_id).expect("legacy load");
        assert_eq!(legacy_loaded.len(), 1);
        assert_eq!(legacy_loaded[0].image_number, None);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn i1_scoped_attached_files_dedup_and_in_place_update_and_spoof_rejection() {
        let root = std::env::temp_dir().join(format!("af-i1-mixed-ref-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");

        let seed_body = json!({
            "attachments": [
                {
                    "name": "A.png",
                    "mimeType": "image/png",
                    "imageNumber": 99,
                    "dataBase64": encode_base64(&i1_minimal_png(3)),
                },
                {
                    "name": "notes.txt",
                    "mimeType": "text/plain",
                    "imageNumber": 77,
                    "dataBase64": encode_base64(b"plain text"),
                }
            ]
        });
        let (seed_sanitized, seed_saved) =
            ingest_chat_attachments(&root, "sessions", "s-i1-mix-ref", &seed_body)
                .expect("ingest seed");
        assert_eq!(seed_sanitized["attachments"][0]["imageNumber"], json!(1));
        assert!(seed_sanitized["attachments"][1]["imageNumber"].is_null());
        register_saved_attachments_as_artifacts_on_db(
            &db,
            &root,
            None,
            Some("s-i1-mix-ref"),
            None,
            None,
            &seed_saved,
        )
        .expect("register seed artifacts");

        let exact_a = format_attachment_line(&seed_saved[0]);
        let quoted_handoff = format!("Prior chat prose quoted:\n{exact_a}\nEnd quote.");
        let appended_quoted =
            append_attachments_prompt_block("follow up", Some(&quoted_handoff), &seed_saved[..1]);
        assert!(appended_quoted.contains("[Attached files]\n"));
        assert!(appended_quoted.contains(&exact_a));

        let unnumbered_a = format!(
            "- A.png (image/png, {} bytes): {}",
            seed_saved[0].size_bytes,
            seed_saved[0].path.display()
        );
        let prompt_with_unnumbered = format!("hello\n\n[Attached files]\n{unnumbered_a}");
        let updated_prompt =
            append_attachments_prompt_block(&prompt_with_unnumbered, None, &seed_saved[..1]);
        assert_eq!(
            updated_prompt,
            format!("hello\n\n[Attached files]\n{exact_a}")
        );

        let passthrough_only = json!({
            "attachments": [
                {
                    "id": seed_saved[1].id,
                    "source": { "type": "artifact", "artifactId": seed_saved[1].id },
                    "mimeType": "image/png",
                    "imageNumber": 99,
                }
            ]
        });
        let (stripped_only, _) =
            stage_session_uploads(&root, "s-i1-mix-ref", &passthrough_only).expect("strip");
        assert!(stripped_only["attachments"][0].get("imageNumber").is_none());

        let mixed_body = json!({
            "attachments": [
                {
                    "id": seed_saved[0].id,
                    "source": { "type": "artifact", "artifactId": seed_saved[0].id },
                    "imageNumber": 99,
                },
                {
                    "id": seed_saved[1].id,
                    "source": { "type": "artifact", "artifactId": seed_saved[1].id },
                    "mimeType": "image/png",
                    "imageNumber": 88,
                },
                {
                    "name": "C.png",
                    "mimeType": "image/png",
                    "imageNumber": 55,
                    "dataBase64": encode_base64(&i1_minimal_png(4)),
                }
            ]
        });
        let (mut staged_body, mut pending) =
            stage_session_uploads(&root, "s-i1-mix-ref", &mixed_body).expect("stage mixed");
        assert!(staged_body["attachments"][0].get("imageNumber").is_none());
        assert!(staged_body["attachments"][1].get("imageNumber").is_none());
        let resolved = resolve_and_assign_body_attachments_on_db(
            &mut staged_body,
            &root,
            &db,
            pending.files_mut(),
        )
        .expect("resolve mixed");
        assert_eq!(resolved.len(), 3);
        assert_eq!(resolved[0].id, seed_saved[0].id);
        assert_eq!(resolved[0].image_number, Some(1));
        assert_eq!(resolved[1].id, seed_saved[1].id);
        assert_eq!(resolved[1].mime_type, "text/plain");
        assert!(!resolved[1].is_image);
        assert_eq!(resolved[1].image_number, None);
        assert_eq!(resolved[2].name, "C.png");
        assert_eq!(resolved[2].image_number, Some(2));
        assert_eq!(staged_body["attachments"][0]["imageNumber"], json!(1));
        assert!(staged_body["attachments"][1]["imageNumber"].is_null());
        assert_eq!(staged_body["attachments"][2]["imageNumber"], json!(2));

        let missing_numbered = SavedChatAttachment {
            id: "missing-id".to_string(),
            name: "missing.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 10,
            path: root.join("does-not-exist.png"),
            is_image: true,
            image_number: Some(1),
        };
        assert!(
            crate::workspace_isolation::StagedReadOnlyAttachments::stage_for_turn(
                &[missing_numbered, seed_saved[0].clone()],
                &[],
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_converted_image_rereference_never_gets_numbered() {
        let root = std::env::temp_dir().join(format!("af-r3-conv-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");

        let body = json!({
            "attachments": [
                {
                    "name": "scan.tiff",
                    "mimeType": "image/tiff",
                    "dataBase64": encode_base64(&i1_minimal_tiff()),
                },
                {
                    "name": "photo.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(12)),
                }
            ]
        });
        let (mut staged, mut pending) =
            stage_session_uploads(&root, "s-r3-conv", &body).expect("stage");
        let resolved_initial =
            resolve_and_assign_body_attachments_on_db(&mut staged, &root, &db, pending.files_mut())
                .expect("initial resolve");
        assert_eq!(resolved_initial[0].image_number, None);
        assert_eq!(resolved_initial[1].image_number, Some(1));
        pending.publish().expect("publish");
        let saved = pending.finish();
        register_saved_attachments_as_artifacts_on_db(
            &db,
            &root,
            None,
            Some("s-r3-conv"),
            None,
            None,
            &saved,
        )
        .expect("register converted batch");

        let conv_flag = db
            .get_policy_flag(&format!(
                "{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{}",
                saved[0].id
            ))
            .expect("flag query");
        let png_flag = db
            .get_policy_flag(&format!(
                "{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{}",
                saved[1].id
            ))
            .expect("png flag query");
        assert_eq!(png_flag, None);

        if saved[0].is_image {
            assert_eq!(conv_flag.as_deref(), Some("1"));

            let mut rereference = json!({
                "attachments": [
                    {
                        "id": saved[0].id,
                        "source": { "type": "artifact", "artifactId": saved[0].id },
                        "imageNumber": 99,
                    },
                    {
                        "id": saved[1].id,
                        "source": { "type": "artifact", "artifactId": saved[1].id },
                        "imageNumber": 88,
                    }
                ]
            });
            let resolved_ref =
                resolve_and_assign_body_attachments_on_db(&mut rereference, &root, &db, &mut [])
                    .expect("rereference resolve");
            assert_eq!(resolved_ref.len(), 2);
            assert_eq!(resolved_ref[0].id, saved[0].id);
            assert_eq!(resolved_ref[0].image_number, None);
            assert_eq!(resolved_ref[1].id, saved[1].id);
            assert_eq!(resolved_ref[1].image_number, Some(1));
            assert!(rereference["attachments"][0]["imageNumber"].is_null());
            assert_eq!(rereference["attachments"][1]["imageNumber"], json!(1));

            let spoofed_rehydrate = vec![json!({
                "id": saved[0].id,
                "source": { "type": "artifact", "artifactId": saved[0].id },
                "imageNumber": 1,
            })];
            let err = rehydrate_saved_attachments_checked(&spoofed_rehydrate, &root, Some(&db))
                .unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT);
            assert_eq!(err.code, "corrupt_attachment_metadata");
        } else {
            assert_eq!(conv_flag, None);
        }

        let synthetic_dir = root.join("chat-attachments/sessions/s-r3-conv-os-indep");
        fs::create_dir_all(&synthetic_dir).expect("mkdir synthetic");
        let jpeg_bytes = vec![0xff, 0xd8, 0xff, 0xd9];
        let synthetic_jpeg_path = synthetic_dir.join("converted.jpg");
        fs::write(&synthetic_jpeg_path, &jpeg_bytes).expect("write jpeg");
        let png_bytes = i1_minimal_png(42);
        let synthetic_png_path = synthetic_dir.join("normal.png");
        fs::write(&synthetic_png_path, &png_bytes).expect("write png");

        let synthetic_conv_id = format!("conv-{}", new_uuid());
        let synthetic_png_id = format!("png-{}", new_uuid());
        let synthetic_batch = vec![
            SavedChatAttachment {
                id: synthetic_conv_id.clone(),
                name: "converted.jpg".to_string(),
                mime_type: "image/jpeg".to_string(),
                size_bytes: jpeg_bytes.len(),
                path: synthetic_jpeg_path,
                is_image: true,
                image_number: None,
            },
            SavedChatAttachment {
                id: synthetic_png_id.clone(),
                name: "normal.png".to_string(),
                mime_type: "image/png".to_string(),
                size_bytes: png_bytes.len(),
                path: synthetic_png_path,
                is_image: true,
                image_number: Some(1),
            },
        ];

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_r3_non_num_flag
                 BEFORE INSERT ON desk_flags
                 WHEN NEW.key LIKE 'artifact_non_numberable:%'
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated flag failure');
                 END;",
            )?;
            Ok(())
        })
        .expect("create fail trigger");
        let rollback_err = register_saved_attachments_as_artifacts_on_db(
            &db,
            &root,
            None,
            Some("s-r3-conv-os-indep"),
            None,
            None,
            &synthetic_batch,
        );
        assert!(rollback_err.is_err());
        assert!(db.get_artifact(&synthetic_conv_id).is_err());
        assert!(db.get_artifact(&synthetic_png_id).is_err());

        db.with_write_tx(|tx| {
            tx.execute_batch("DROP TRIGGER fail_r3_non_num_flag;")?;
            Ok(())
        })
        .expect("drop fail trigger");

        register_saved_attachments_as_artifacts_on_db(
            &db,
            &root,
            None,
            Some("s-r3-conv-os-indep"),
            None,
            None,
            &synthetic_batch,
        )
        .expect("register synthetic batch");
        assert_eq!(
            db.get_policy_flag(&format!(
                "{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{synthetic_conv_id}"
            ))
            .expect("synthetic conv flag")
            .as_deref(),
            Some("1")
        );
        assert_eq!(
            db.get_policy_flag(&format!(
                "{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{synthetic_png_id}"
            ))
            .expect("synthetic png flag"),
            None
        );

        let mut synthetic_ref = json!({
            "attachments": [
                {
                    "id": synthetic_conv_id,
                    "source": { "type": "artifact", "artifactId": synthetic_conv_id },
                    "imageNumber": 99,
                },
                {
                    "id": synthetic_png_id,
                    "source": { "type": "artifact", "artifactId": synthetic_png_id },
                    "imageNumber": 88,
                }
            ]
        });
        let synthetic_resolved =
            resolve_and_assign_body_attachments_on_db(&mut synthetic_ref, &root, &db, &mut [])
                .expect("synthetic rereference");
        assert_eq!(synthetic_resolved[0].image_number, None);
        assert_eq!(synthetic_resolved[1].image_number, Some(1));
        assert!(synthetic_ref["attachments"][0]["imageNumber"].is_null());
        assert_eq!(synthetic_ref["attachments"][1]["imageNumber"], json!(1));

        let synthetic_spoof_err = rehydrate_saved_attachments_checked(
            &[json!({
                "id": synthetic_conv_id,
                "source": { "type": "artifact", "artifactId": synthetic_conv_id },
                "imageNumber": 1,
            })],
            &root,
            Some(&db),
        )
        .unwrap_err();
        assert_eq!(synthetic_spoof_err.status, StatusCode::CONFLICT);
        assert_eq!(synthetic_spoof_err.code, "corrupt_attachment_metadata");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_room_converted_image_flag_parity_and_session_rereference() {
        let root = std::env::temp_dir().join(format!("af-r3-room-conv-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");

        db.create_bot(&json!({
            "botId": "b-r3-conv-room",
            "slug": "b-r3-conv-room",
            "displayName": "Conv Room Bot",
            "agentHarness": "codex"
        }))
        .expect("bot");
        db.create_or_upsert_p4_room(&json!({
            "roomId": "r-r3-conv",
            "name": "R3 Conv Room",
            "memberBotIds": ["b-r3-conv-room"],
        }))
        .expect("room");
        let flags = af_desk_db::room_summary::RoomGrantFlags {
            queue_key_prefix: "test_q:r-r3-conv:".to_string(),
            queue_value: "0".to_string(),
            steer_key: "test_s:r-r3-conv".to_string(),
            steer_value: Box::new(|_| "0".to_string()),
        };
        let room_body = json!({
            "content": "room converted image parity",
            "attachments": [
                {
                    "name": "converted.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(51)),
                },
                {
                    "name": "regular.png",
                    "mimeType": "image/png",
                    "dataBase64": encode_base64(&i1_minimal_png(52)),
                }
            ]
        });

        let (sanitized_rb, mut pending_rb) =
            prepare_room_uploads(&root, "r-r3-conv", &room_body).expect("prep rb");
        let rb_conv_id = pending_rb.files()[0].id.clone();
        let rb_conv_path = pending_rb.files()[0].path.clone();
        pending_rb.files_mut()[0].is_image = true;
        pending_rb.files_mut()[0].image_number = None;
        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_room_non_num_flag
                 BEFORE INSERT ON desk_flags
                 WHEN NEW.key LIKE 'artifact_non_numberable:%'
                 BEGIN
                     SELECT RAISE(ABORT, 'simulated room flag failure');
                 END;",
            )?;
            Ok(())
        })
        .expect("create room fail trigger");
        let rb_err = db.send_p4_room_request(
            "r-r3-conv",
            &sanitized_rb,
            &flags,
            None,
            Some(&mut |tx| pending_rb.publish_room(tx, "r-r3-conv")),
        );
        assert!(rb_err.is_err());
        assert!(db.get_artifact(&rb_conv_id).is_err());
        assert!(!rb_conv_path.exists());
        db.with_write_tx(|tx| {
            tx.execute_batch("DROP TRIGGER fail_room_non_num_flag;")?;
            Ok(())
        })
        .expect("drop room fail trigger");

        let (sanitized_ok, mut pending_ok) =
            prepare_room_uploads(&root, "r-r3-conv", &room_body).expect("prep ok");
        pending_ok.files_mut()[0].is_image = true;
        pending_ok.files_mut()[0].image_number = None;
        pending_ok.files_mut()[1].is_image = true;
        pending_ok.files_mut()[1].image_number = Some(1);
        let conv_id = pending_ok.files()[0].id.clone();
        let reg_id = pending_ok.files()[1].id.clone();
        let sent = db
            .send_p4_room_request(
                "r-r3-conv",
                &sanitized_ok,
                &flags,
                None,
                Some(&mut |tx| pending_ok.publish_room(tx, "r-r3-conv")),
            )
            .expect("room send ok");
        let msg_id = sent["message"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();

        assert_eq!(
            db.get_policy_flag(&format!("{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{conv_id}"))
                .expect("conv flag")
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            db.get_policy_flag(&format!("{ARTIFACT_NON_NUMBERABLE_FLAG_PREFIX}{reg_id}"))
                .expect("reg flag"),
            None
        );

        let loaded = load_room_turn_attachments(&db, &root, "r-r3-conv", &msg_id).expect("load");
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].image_number, None);
        assert_eq!(loaded[1].image_number, Some(1));

        let mut session_ref = json!({
            "attachments": [
                {
                    "id": conv_id,
                    "source": { "type": "artifact", "artifactId": conv_id },
                    "imageNumber": 77,
                },
                {
                    "id": reg_id,
                    "source": { "type": "artifact", "artifactId": reg_id },
                    "imageNumber": 66,
                }
            ]
        });
        let resolved =
            resolve_and_assign_body_attachments_on_db(&mut session_ref, &root, &db, &mut [])
                .expect("session rereference from room");
        assert_eq!(resolved[0].image_number, None);
        assert_eq!(resolved[1].image_number, Some(1));
        assert!(session_ref["attachments"][0]["imageNumber"].is_null());
        assert_eq!(session_ref["attachments"][1]["imageNumber"], json!(1));

        db.with_write_tx(|tx| {
            af_desk_db::rooms::set_room_attachment_image_number_tx(
                tx,
                "r-r3-conv",
                &conv_id,
                Some(1),
            )?;
            Ok(())
        })
        .expect("spoof room image number");
        let spoof_err = load_room_turn_attachments(&db, &root, "r-r3-conv", &msg_id).unwrap_err();
        assert!(matches!(
            spoof_err,
            af_desk_db::DbError::Conflict {
                code: "corrupt_attachment_metadata",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_resolve_enforces_combined_total_limit_and_rejects_duplicate_and_missing_sha() {
        let root = std::env::temp_dir().join(format!("af-r3-limits-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");

        let dir = root.join("chat-attachments/sessions-v2/limits");
        fs::create_dir_all(&dir).expect("mkdir");
        let make_ref_file = |id: &str, name: &str, bytes: &[u8], sha: Option<String>| {
            let path = dir.join(format!("{id}-{name}"));
            fs::write(&path, bytes).expect("write");
            let rel = relative_attachment_path(&root, &path).expect("rel");
            db.register_artifact(&RegisterArtifactParams {
                id,
                kind: "image",
                name,
                media_type: "image/png",
                rel_path: &rel,
                size_bytes: bytes.len() as i64,
                sha256: sha.as_deref(),
                project_id: None,
                session_id: Some("s-r3-limits"),
                thread_id: None,
                item_id: None,
            })
            .expect("register");
            path
        };

        let mut big_a = i1_minimal_png(1);
        big_a.resize(7 * 1024 * 1024, 0);
        let sha_a = format!("{:x}", Sha256::digest(&big_a));
        let _ = make_ref_file("art-a", "a.png", &big_a, Some(sha_a.clone()));

        let mut dup_body = json!({
            "attachments": [
                { "id": "art-a", "source": { "type": "artifact", "artifactId": "art-a" } },
                { "id": "art-a", "source": { "type": "artifact", "artifactId": "art-a" } }
            ]
        });
        let dup_err = resolve_and_assign_body_attachments_on_db(&mut dup_body, &root, &db, &mut [])
            .unwrap_err();
        assert_eq!(dup_err.status, StatusCode::BAD_REQUEST);
        assert_eq!(dup_err.code, "duplicate_attachment");

        let mut big_b = i1_minimal_png(2);
        big_b.resize(6 * 1024 * 1024, 0);
        let sha_b = format!("{:x}", Sha256::digest(&big_b));
        let _ = make_ref_file("art-b", "b.png", &big_b, Some(sha_b));

        let mut two_refs_body = json!({
            "attachments": [
                { "id": "art-a", "source": { "type": "artifact", "artifactId": "art-a" } },
                { "id": "art-b", "source": { "type": "artifact", "artifactId": "art-b" } }
            ]
        });
        let two_err =
            resolve_and_assign_body_attachments_on_db(&mut two_refs_body, &root, &db, &mut [])
                .unwrap_err();
        assert_eq!(two_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(two_err.code, "attachment_too_large");

        let mut upload_bytes = i1_minimal_png(3);
        upload_bytes.resize(6 * 1024 * 1024, 0);
        let upload_path = dir.join("up-c.png");
        fs::write(&upload_path, &upload_bytes).expect("write up");
        let mut uploaded = vec![SavedChatAttachment {
            id: "up-c".to_string(),
            name: "c.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: upload_bytes.len(),
            path: upload_path,
            is_image: true,
            image_number: Some(1),
        }];
        let mut mixed_body = json!({
            "attachments": [
                { "id": "art-a", "source": { "type": "artifact", "artifactId": "art-a" } },
                { "id": "up-c", "source": { "type": "artifact", "artifactId": "up-c" } }
            ]
        });
        let mix_err =
            resolve_and_assign_body_attachments_on_db(&mut mixed_body, &root, &db, &mut uploaded)
                .unwrap_err();
        assert_eq!(mix_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(mix_err.code, "attachment_too_large");

        let small_png = i1_minimal_png(4);
        let _ = make_ref_file("art-no-sha", "nosha.png", &small_png, None);
        let mut no_sha_body = json!({
            "attachments": [
                { "id": "art-no-sha", "source": { "type": "artifact", "artifactId": "art-no-sha" } }
            ]
        });
        let no_sha_err =
            resolve_and_assign_body_attachments_on_db(&mut no_sha_body, &root, &db, &mut [])
                .unwrap_err();
        assert_eq!(no_sha_err.status, StatusCode::CONFLICT);
        assert_eq!(no_sha_err.code, "attachment_unavailable");

        let _ = make_ref_file(
            "art-blank-sha",
            "blank.png",
            &small_png,
            Some("   ".to_string()),
        );
        let mut blank_sha_body = json!({
            "attachments": [
                { "id": "art-blank-sha", "source": { "type": "artifact", "artifactId": "art-blank-sha" } }
            ]
        });
        let blank_err =
            resolve_and_assign_body_attachments_on_db(&mut blank_sha_body, &root, &db, &mut [])
                .unwrap_err();
        assert_eq!(blank_err.status, StatusCode::CONFLICT);
        assert_eq!(blank_err.code, "attachment_unavailable");

        let mut oversized = i1_minimal_png(5);
        oversized.resize(MAX_SINGLE_ATTACHMENT_BYTES + 1, 0);
        let sha_over = format!("{:x}", Sha256::digest(&oversized));
        let _ = make_ref_file("art-over", "over.png", &oversized, Some(sha_over));
        let mut over_body = json!({
            "attachments": [
                { "id": "art-over", "source": { "type": "artifact", "artifactId": "art-over" } }
            ]
        });
        let over_err =
            resolve_and_assign_body_attachments_on_db(&mut over_body, &root, &db, &mut [])
                .unwrap_err();
        assert_eq!(over_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(over_err.code, "attachment_too_large");

        let meta_over_path = dir.join("art-over-meta-over.png");
        fs::write(&meta_over_path, &small_png).expect("write meta over");
        let meta_over_rel = relative_attachment_path(&root, &meta_over_path).expect("rel");
        let meta_over_sha = format!("{:x}", Sha256::digest(&small_png));
        db.register_artifact(&RegisterArtifactParams {
            id: "art-over-meta",
            kind: "image",
            name: "over-meta.png",
            media_type: "image/png",
            rel_path: &meta_over_rel,
            size_bytes: (MAX_SINGLE_ATTACHMENT_BYTES + 1) as i64,
            sha256: Some(&meta_over_sha),
            project_id: None,
            session_id: Some("s-r3-limits"),
            thread_id: None,
            item_id: None,
        })
        .expect("register meta over");
        let mut meta_over_body = json!({
            "attachments": [
                { "id": "art-over-meta", "source": { "type": "artifact", "artifactId": "art-over-meta" } }
            ]
        });
        let meta_over_err =
            resolve_and_assign_body_attachments_on_db(&mut meta_over_body, &root, &db, &mut [])
                .unwrap_err();
        assert_eq!(meta_over_err.status, StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(meta_over_err.code, "attachment_too_large");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_non_image_with_image_number_rejected_as_corrupt_metadata() {
        let root = std::env::temp_dir().join(format!("af-r3-corrupt-{}", new_uuid()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open db");

        let att_dir = root.join("chat-attachments/sessions/corrupt");
        fs::create_dir_all(&att_dir).expect("mkdir");
        let txt_path = att_dir.join("note.txt");
        fs::write(&txt_path, b"hello").expect("write txt");
        let txt_sha = format!("{:x}", Sha256::digest(b"hello"));
        let rel_txt = relative_attachment_path(&root, &txt_path).expect("rel");
        db.register_artifact(&RegisterArtifactParams {
            id: "txt-1",
            kind: "file",
            name: "note.txt",
            media_type: "text/plain",
            rel_path: &rel_txt,
            size_bytes: 5,
            sha256: Some(&txt_sha),
            project_id: None,
            session_id: Some("s-r3-corrupt"),
            thread_id: None,
            item_id: None,
        })
        .expect("reg txt");

        let err = rehydrate_saved_attachments_checked(
            &[json!({
                "id": "txt-1",
                "source": { "type": "artifact", "artifactId": "txt-1" },
                "imageNumber": 2,
            })],
            &root,
            Some(&db),
        )
        .unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "corrupt_attachment_metadata");

        let tiff_bytes = i1_minimal_tiff();
        let tiff_path = att_dir.join("raw.tiff");
        fs::write(&tiff_path, &tiff_bytes).expect("write tiff");
        let tiff_sha = format!("{:x}", Sha256::digest(&tiff_bytes));
        let rel_tiff = relative_attachment_path(&root, &tiff_path).expect("rel tiff");
        db.register_artifact(&RegisterArtifactParams {
            id: "tiff-1",
            kind: "image",
            name: "raw.tiff",
            media_type: "image/tiff",
            rel_path: &rel_tiff,
            size_bytes: tiff_bytes.len() as i64,
            sha256: Some(&tiff_sha),
            project_id: None,
            session_id: Some("s-r3-corrupt"),
            thread_id: None,
            item_id: None,
        })
        .expect("reg tiff");
        let tiff_err = rehydrate_saved_attachments_checked(
            &[json!({
                "id": "tiff-1",
                "source": { "type": "artifact", "artifactId": "tiff-1" },
                "imageNumber": 1,
            })],
            &root,
            Some(&db),
        )
        .unwrap_err();
        assert_eq!(tiff_err.status, StatusCode::CONFLICT);
        assert_eq!(tiff_err.code, "corrupt_attachment_metadata");

        db.create_bot(&json!({
            "botId": "b-r3-room",
            "slug": "b-r3-room",
            "displayName": "Room Bot",
            "agentHarness": "codex"
        }))
        .expect("bot");
        db.create_or_upsert_p4_room(&json!({
            "roomId": "r-r3-corrupt",
            "name": "R3 Corrupt Room",
            "memberBotIds": ["b-r3-room"],
        }))
        .expect("room");
        let flags = af_desk_db::room_summary::RoomGrantFlags {
            queue_key_prefix: "test_q:r-r3-corrupt:".to_string(),
            queue_value: "0".to_string(),
            steer_key: "test_s:r-r3-corrupt".to_string(),
            steer_value: Box::new(|_| "0".to_string()),
        };
        let room_file_id = new_uuid();
        let sent = db
            .send_p4_room_request(
                "r-r3-corrupt",
                &json!({ "content": "file with spoofed img num" }),
                &flags,
                None,
                Some(&mut |tx| {
                    let rel = "chat-attachments/rooms/r-r3-corrupt/note.txt";
                    let path = root.join(rel);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(&path, b"hello").unwrap();
                    let sha = format!("{:x}", Sha256::digest(b"hello"));
                    af_desk_db::rooms::register_room_attachment_tx(
                        tx,
                        "r-r3-corrupt",
                        &RegisterArtifactParams {
                            id: &room_file_id,
                            kind: "file",
                            name: "note.txt",
                            media_type: "text/plain",
                            rel_path: rel,
                            size_bytes: 5,
                            sha256: Some(&sha),
                            project_id: None,
                            session_id: None,
                            thread_id: None,
                            item_id: None,
                        },
                    )?;
                    af_desk_db::rooms::set_room_attachment_image_number_tx(
                        tx,
                        "r-r3-corrupt",
                        &room_file_id,
                        Some(2),
                    )?;
                    Ok(vec![room_file_id.clone()])
                }),
            )
            .expect("room send");
        let msg_id = sent["message"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let room_err = load_room_turn_attachments(&db, &root, "r-r3-corrupt", &msg_id).unwrap_err();
        assert!(matches!(
            room_err,
            af_desk_db::DbError::Conflict {
                code: "corrupt_attachment_metadata",
                ..
            }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r3_attached_files_block_updates_existing_numbered_line_in_place() {
        let a_v1 = SavedChatAttachment {
            id: "a-id".to_string(),
            name: "A.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 42,
            path: PathBuf::from("/tmp/af-r3/A.png"),
            is_image: true,
            image_number: Some(1),
        };
        let prompt = "follow up\n\n[Attached files]\n- [Image #2] A.png (image/png, 42 bytes): /tmp/af-r3/A.png";
        let updated = append_attachments_prompt_block(prompt, None, &[a_v1.clone()]);
        assert_eq!(
            updated,
            "follow up\n\n[Attached files]\n- [Image #1] A.png (image/png, 42 bytes): /tmp/af-r3/A.png"
        );
        assert_eq!(updated.matches("[Attached files]").count(), 1);
        assert!(!updated.contains("[Image #2]"));

        let mut a_unnum = a_v1;
        a_unnum.image_number = None;
        let cleared = append_attachments_prompt_block(prompt, None, &[a_unnum]);
        assert_eq!(
            cleared,
            "follow up\n\n[Attached files]\n- A.png (image/png, 42 bytes): /tmp/af-r3/A.png"
        );
        assert_eq!(cleared.matches("[Attached files]").count(), 1);
        assert!(!cleared.contains("[Image #2]"));
    }

    #[test]
    fn r2_stage_bot_tx_marks_unnumbered_image_non_numberable_for_session_reuse() {
        let root = std::env::temp_dir().join(format!("af-r2-bot-nonnum-{}", new_uuid()));
        fs::create_dir_all(&root).expect("mkdir root");
        let db = DeskDb::open_in_memory(Some(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../af-desk-db/migrations"
        ))))
        .expect("open db");
        let bot_dir = root.join("chat-attachments/bots/b1/c1");
        fs::create_dir_all(&bot_dir).expect("mkdir bot dir");
        let canon_root = fs::canonicalize(&root).expect("canon root");
        let canon_bot_dir = fs::canonicalize(&bot_dir).expect("canon bot dir");
        let conv_id = format!("bot-conv-{}", new_uuid());
        let ok_id = format!("bot-ok-{}", new_uuid());
        let conv_bytes = vec![0xff, 0xd8, 0xff, 0xd9];
        let ok_bytes = i1_minimal_png(7);
        let mut pending = PendingUploads {
            files: vec![
                SavedChatAttachment {
                    id: conv_id.clone(),
                    name: "converted.jpg".to_string(),
                    mime_type: "image/jpeg".to_string(),
                    size_bytes: conv_bytes.len(),
                    path: canon_bot_dir.join(format!("{conv_id}-converted.jpg")),
                    is_image: true,
                    image_number: None,
                },
                SavedChatAttachment {
                    id: ok_id.clone(),
                    name: "ok.png".to_string(),
                    mime_type: "image/png".to_string(),
                    size_bytes: ok_bytes.len(),
                    path: canon_bot_dir.join(format!("{ok_id}-ok.png")),
                    is_image: true,
                    image_number: Some(1),
                },
            ],
            contents: vec![conv_bytes, ok_bytes],
            data_dir: canon_root,
            directory: canon_bot_dir,
            bot_scope: Some(BotUploadScope {
                bot_id: "b1".to_string(),
                conversation_id: "c1".to_string(),
            }),
            staged_request_dir: None,
            staged_manifest: None,
            committed: false,
            published: 0,
            published_identities: Vec::new(),
            #[cfg(unix)]
            published_dir_fd: None,
        };
        db.with_write_tx(|tx| pending.stage_bot_tx(tx, "owner-r2"))
            .expect("stage bot tx");
        pending.mark_committed();
        let saved = pending.publish_committed().expect("publish committed");
        assert_eq!(saved.len(), 2);
        assert_eq!(
            db.get_policy_flag(&artifact_non_numberable_flag_key(&conv_id))
                .expect("conv flag")
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            db.get_policy_flag(&artifact_non_numberable_flag_key(&ok_id))
                .expect("ok flag"),
            None
        );

        let mut reuse_body = json!({
            "attachments": [
                { "id": conv_id, "source": { "type": "artifact", "artifactId": conv_id } },
                { "id": ok_id, "source": { "type": "artifact", "artifactId": ok_id } }
            ]
        });
        let resolved =
            resolve_and_assign_body_attachments_on_db(&mut reuse_body, &root, &db, &mut [])
                .expect("resolve reused bot attachments");
        assert_eq!(resolved.len(), 2);
        assert_eq!(resolved[0].image_number, None);
        assert_eq!(resolved[1].image_number, Some(1));
        assert!(reuse_body["attachments"][0]["imageNumber"].is_null());
        assert_eq!(reuse_body["attachments"][1]["imageNumber"], json!(1));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r2_rehydrate_strictly_validates_image_number_and_requires_sha256() {
        let root = std::env::temp_dir().join(format!("af-r2-rehydrate-{}", new_uuid()));
        let sess_dir = root.join("chat-attachments/sessions/s-r2");
        fs::create_dir_all(&sess_dir).expect("mkdir sess");
        let db = DeskDb::open_in_memory(Some(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../af-desk-db/migrations"
        ))))
        .expect("open db");
        let png = i1_minimal_png(9);
        let file_path = sess_dir.join("img.png");
        fs::write(&file_path, &png).expect("write png");
        let sha = sha256_hex_file(&file_path).expect("sha");

        for bad in [
            json!(0),
            json!(5),
            json!(99),
            json!(-1),
            json!(1.5),
            json!("1"),
            json!(true),
            json!({}),
            json!([]),
        ] {
            let items = vec![json!({
                "name": "img.png",
                "mimeType": "image/png",
                "path": file_path.to_string_lossy(),
                "sizeBytes": png.len(),
                "sha256": sha,
                "imageNumber": bad,
            })];
            let err = rehydrate_saved_attachments_checked(&items, &root, Some(&db)).unwrap_err();
            assert_eq!(err.status, StatusCode::CONFLICT);
            assert_eq!(err.code, "corrupt_attachment_metadata", "bad={bad}");
        }

        let no_hash_art_id = format!("no-sha-{}", new_uuid());
        let rel = relative_attachment_path(&root, &file_path).expect("rel");
        db.with_write_tx(|tx| {
            af_desk_db::write_sessions::register_artifact_tx(
                tx,
                &RegisterArtifactParams {
                    id: &no_hash_art_id,
                    kind: "image",
                    name: "img.png",
                    media_type: "image/png",
                    rel_path: &rel,
                    size_bytes: png.len() as i64,
                    sha256: None,
                    project_id: None,
                    session_id: Some("s-r2"),
                    thread_id: None,
                    item_id: None,
                },
            )
        })
        .expect("register no-sha artifact");
        let missing_sha_items = vec![json!({
            "id": no_hash_art_id,
            "source": { "type": "artifact", "artifactId": no_hash_art_id },
            "name": "img.png",
            "mimeType": "image/png",
            "sizeBytes": png.len(),
            "imageNumber": 1,
        })];
        let err =
            rehydrate_saved_attachments_checked(&missing_sha_items, &root, Some(&db)).unwrap_err();
        assert_eq!(err.status, StatusCode::CONFLICT);
        assert_eq!(err.code, "attachment_unavailable");

        let missing_both_items = vec![json!({
            "name": "img.png",
            "mimeType": "image/png",
            "path": file_path.to_string_lossy(),
            "imageNumber": 1,
        })];
        let err2 =
            rehydrate_saved_attachments_checked(&missing_both_items, &root, Some(&db)).unwrap_err();
        assert_eq!(err2.status, StatusCode::CONFLICT);
        assert_eq!(err2.code, "attachment_unavailable");

        let valid_items = vec![
            json!({
                "name": "img.png",
                "mimeType": "image/png",
                "path": file_path.to_string_lossy(),
                "sizeBytes": png.len(),
                "sha256": sha,
                "imageNumber": Value::Null,
            }),
            json!({
                "name": "img.png",
                "mimeType": "image/png",
                "path": file_path.to_string_lossy(),
                "sizeBytes": png.len(),
                "sha256": sha,
                "imageNumber": 1,
            }),
        ];
        let ok = rehydrate_saved_attachments_checked(&valid_items, &root, Some(&db))
            .expect("valid rehydrate");
        assert_eq!(ok.len(), 2);
        assert_eq!(ok[0].image_number, None);
        assert_eq!(ok[1].image_number, Some(1));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn r2_prevalidate_rejects_duplicate_and_missing_hash_before_session_create() {
        let root = std::env::temp_dir().join(format!("af-r2-preval-{}", new_uuid()));
        let sess_dir = root.join("chat-attachments/sessions/s-pre");
        fs::create_dir_all(&sess_dir).expect("mkdir sess");
        let db = DeskDb::open_in_memory(Some(Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../af-desk-db/migrations"
        ))))
        .expect("open db");
        let png = i1_minimal_png(11);
        let file_path = sess_dir.join("a.png");
        fs::write(&file_path, &png).expect("write png");
        let rel = relative_attachment_path(&root, &file_path).expect("rel");
        let sha = sha256_hex_file(&file_path).expect("sha");

        let good_id = format!("good-{}", new_uuid());
        let no_sha_id = format!("nosha-{}", new_uuid());
        db.with_write_tx(|tx| {
            af_desk_db::write_sessions::register_artifact_tx(
                tx,
                &RegisterArtifactParams {
                    id: &good_id,
                    kind: "image",
                    name: "a.png",
                    media_type: "image/png",
                    rel_path: &rel,
                    size_bytes: png.len() as i64,
                    sha256: Some(&sha),
                    project_id: None,
                    session_id: Some("s-pre"),
                    thread_id: None,
                    item_id: None,
                },
            )?;
            af_desk_db::write_sessions::register_artifact_tx(
                tx,
                &RegisterArtifactParams {
                    id: &no_sha_id,
                    kind: "image",
                    name: "a.png",
                    media_type: "image/png",
                    rel_path: &rel,
                    size_bytes: png.len() as i64,
                    sha256: None,
                    project_id: None,
                    session_id: Some("s-pre"),
                    thread_id: None,
                    item_id: None,
                },
            )
        })
        .expect("seed artifacts");

        let dup_err = prevalidate_body_attachments_on_db(
            &json!({
                "attachments": [
                    { "id": good_id, "source": { "type": "artifact", "artifactId": good_id } },
                    { "id": good_id, "source": { "type": "artifact", "artifactId": good_id } }
                ]
            }),
            &root,
            &db,
        )
        .unwrap_err();
        assert_eq!(dup_err.status, StatusCode::BAD_REQUEST);
        assert_eq!(dup_err.code, "duplicate_attachment");

        let missing_sha_err = prevalidate_body_attachments_on_db(
            &json!({
                "attachments": [
                    { "id": no_sha_id, "source": { "type": "artifact", "artifactId": no_sha_id } }
                ]
            }),
            &root,
            &db,
        )
        .unwrap_err();
        assert_eq!(missing_sha_err.status, StatusCode::CONFLICT);
        assert_eq!(missing_sha_err.code, "attachment_unavailable");

        let _ = fs::remove_dir_all(&root);
    }
}
