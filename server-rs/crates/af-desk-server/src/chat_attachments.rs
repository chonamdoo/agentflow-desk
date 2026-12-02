use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use af_desk_db::write::new_uuid;
use http::StatusCode;
use serde_json::{Value, json};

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

pub fn format_attachments_prompt_block(attachments: &[SavedChatAttachment]) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(attachments.len() + 1);
    lines.push("[Attached files — inspect with Read tool]".to_string());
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

pub fn format_attachments_summary(attachments: &[SavedChatAttachment]) -> Option<String> {
    if attachments.is_empty() {
        return None;
    }
    let names: Vec<&str> = attachments.iter().map(|a| a.name.as_str()).collect();
    Some(format!("[첨부: {}]", names.join(", ")))
}

pub fn ingest_chat_attachments(
    data_dir: &Path,
    scope_kind: &str,
    scope_id: &str,
    body: &Value,
) -> Result<(Value, Vec<SavedChatAttachment>), AttachmentError> {
    let raw_list = body
        .get("input")
        .and_then(|v| v.get("attachments"))
        .or_else(|| body.get("attachments"))
        .and_then(Value::as_array);
    let Some(items) = raw_list else {
        return Ok((body.clone(), Vec::new()));
    };
    if items.is_empty() {
        return Ok((body.clone(), Vec::new()));
    }
    if items.len() > MAX_CHAT_ATTACHMENTS {
        return Err(AttachmentError::new(
            StatusCode::BAD_REQUEST,
            "too_many_attachments",
            format!("At most {MAX_CHAT_ATTACHMENTS} attachments are allowed per message"),
        ));
    }

    let mut prepared: Vec<(String, &'static str, &'static str, bool, Vec<u8>)> =
        Vec::with_capacity(items.len());
    let mut total_bytes = 0usize;
    let mut passthrough_only = true;

    for (index, item) in items.iter().enumerate() {
        let Some(raw_b64) = item
            .get("dataBase64")
            .or_else(|| item.get("dataUrl"))
            .or_else(|| item.get("base64"))
            .and_then(Value::as_str)
            .map(str::trim)
        else {
            continue;
        };
        passthrough_only = false;
        if raw_b64.is_empty() {
            return Err(AttachmentError::new(
                StatusCode::BAD_REQUEST,
                "invalid_attachment_encoding",
                "Attachment base64 payload must not be empty",
            ));
        }
        let (inferred_mime, encoded_body) = split_data_url_prefix(raw_b64);
        let declared_mime = item
            .get("mimeType")
            .or_else(|| item.get("mediaType"))
            .or_else(|| item.get("contentType"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(inferred_mime)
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
        let bytes = decode_base64_relaxed(encoded_body).ok_or_else(|| {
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
        let (verified_mime, ext, is_image) = verify_mime_and_magic(declared_mime, &bytes)?;
        let raw_name = item
            .get("name")
            .or_else(|| item.get("filename"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let safe_name = sanitize_attachment_name(raw_name, index + 1, ext);
        prepared.push((safe_name, verified_mime, ext, is_image, bytes));
    }

    if passthrough_only {
        return Ok((body.clone(), Vec::new()));
    }

    let safe_scope_kind = sanitize_path_segment(scope_kind, "chat");
    let safe_scope_id = sanitize_path_segment(scope_id, "default");
    let root_dir = ensure_contained_dir(data_dir, &safe_scope_kind, &safe_scope_id)?;

    let mut saved = Vec::with_capacity(prepared.len());
    for (safe_name, mime_type, _ext, is_image, bytes) in prepared {
        let id = new_uuid();
        let disk_name = format!("{id}-{safe_name}");
        let dest_path = root_dir.join(&disk_name);
        write_bytes_atomic(&dest_path, &bytes).map_err(|err| {
            AttachmentError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "attachment_storage_failed",
                format!("Failed to persist attachment: {err}"),
            )
        })?;
        saved.push(SavedChatAttachment {
            id,
            name: safe_name,
            mime_type: mime_type.to_string(),
            size_bytes: bytes.len(),
            path: dest_path,
            is_image,
        });
    }

    let metadata_values: Vec<Value> = saved
        .iter()
        .map(|att| {
            json!({
                "id": att.id,
                "name": att.name,
                "mimeType": att.mime_type,
                "sizeBytes": att.size_bytes,
                "path": att.path.to_string_lossy(),
                "kind": if att.is_image { "image" } else { "file" }
            })
        })
        .collect();

    let mut sanitized_body = body.clone();
    if let Some(obj) = sanitized_body.as_object_mut() {
        if obj.contains_key("attachments") {
            obj.insert("attachments".to_string(), Value::Array(metadata_values.clone()));
        }
        if let Some(input_obj) = obj.get_mut("input").and_then(Value::as_object_mut)
            && input_obj.contains_key("attachments")
        {
            input_obj.insert("attachments".to_string(), Value::Array(metadata_values));
        }
    }

    Ok((sanitized_body, saved))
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

fn verify_mime_and_magic(
    declared_mime: &str,
    bytes: &[u8],
) -> Result<(&'static str, &'static str, bool), AttachmentError> {
    let normalized = declared_mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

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
        "text/plain" | "text/x-log" => ensure_utf8_text(bytes, "text/plain", "txt"),
        "text/markdown" | "text/x-markdown" => ensure_utf8_text(bytes, "text/markdown", "md"),
        "text/csv" => ensure_utf8_text(bytes, "text/csv", "csv"),
        "application/json" | "text/json" => ensure_utf8_text(bytes, "application/json", "json"),
        _ => Err(AttachmentError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_attachment_type",
            format!("Unsupported attachment MIME type: {declared_mime}"),
        )),
    }
}

fn ensure_utf8_text(
    bytes: &[u8],
    mime: &'static str,
    ext: &'static str,
) -> Result<(&'static str, &'static str, bool), AttachmentError> {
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
    let base_name = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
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

fn ensure_contained_dir(
    data_dir: &Path,
    scope_kind: &str,
    scope_id: &str,
) -> Result<PathBuf, AttachmentError> {
    fs::create_dir_all(data_dir).map_err(|err| {
        AttachmentError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "attachment_storage_failed",
            err.to_string(),
        )
    })?;
    let canon_data = fs::canonicalize(data_dir).map_err(|err| {
        AttachmentError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "attachment_storage_failed",
            err.to_string(),
        )
    })?;
    let mut cur = canon_data.clone();
    for seg in ["chat-attachments", scope_kind, scope_id] {
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                    return Err(AttachmentError::new(
                        StatusCode::FORBIDDEN,
                        "attachment_path_escape",
                        "Attachment storage directory is invalid",
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|create_err| {
                    AttachmentError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "attachment_storage_failed",
                        create_err.to_string(),
                    )
                })?;
            }
            Err(err) => {
                return Err(AttachmentError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "attachment_storage_failed",
                    err.to_string(),
                ));
            }
        }
    }
    let canon_target = fs::canonicalize(&cur).map_err(|err| {
        AttachmentError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "attachment_storage_failed",
            err.to_string(),
        )
    })?;
    if !canon_target.starts_with(&canon_data) {
        return Err(AttachmentError::new(
            StatusCode::FORBIDDEN,
            "attachment_path_escape",
            "Attachment path escapes desk data directory",
        ));
    }
    Ok(canon_target)
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "Missing parent dir")
    })?;
    let tmp_name = format!(".tmp-{}", new_uuid());
    let tmp_path = parent.join(tmp_name);
    let mut file = fs::File::create(&tmp_path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp_path, path)?;
    Ok(())
}

fn decode_base64_relaxed(encoded: &str) -> Option<Vec<u8>> {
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
    fn ingests_valid_png_and_strips_base64_from_body() {
        let root = std::env::temp_dir().join(format!("af-chat-att-ok-{}", new_uuid()));
        fs::create_dir_all(&root).expect("temp dir");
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
        assert_eq!(saved[0].name, "bug_shot.png");
        assert_eq!(saved[0].mime_type, "image/png");
        assert!(saved[0].is_image);
        assert!(saved[0].path.exists());
        assert_eq!(fs::read(&saved[0].path).expect("read"), png);
        assert!(sanitized["attachments"][0].get("dataBase64").is_none());
        assert_eq!(sanitized["attachments"][0]["name"], "bug_shot.png");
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
}
