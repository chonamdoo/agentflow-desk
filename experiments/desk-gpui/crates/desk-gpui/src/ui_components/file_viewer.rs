use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use desk_protocol::file_viewer::{
    FileMetaResponse, FileViewerClientError, GalleryItem, GalleryResponse,
    MAX_EXECUTABLE_SOURCE_BYTES, MAX_IMAGE_PREVIEW_BYTES, MAX_PDF_PREVIEW_BYTES,
    MAX_RAW_SERVE_BYTES, MAX_SVG_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES, ViewerKind,
    etags_match_strict, is_executable_meta, is_strong_etag, validate_executable_source_bytes,
};
use gpui::{
    AnyElement, Div, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton, ObjectFit,
    ParentElement, RenderImage, ScrollHandle, SharedString, Styled, StyledImage, div, img, px, rgb,
    rgba,
};
use serde_json::Value;

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, border, component_size, danger_pill_colors, dim, radius, space,
    type_scale,
};
use crate::ui_components::{
    nara::NaraDisplayLang, render_block_scroll_viewport, render_sunk_toggle_group,
};

pub const MAX_TABLE_ROWS: usize = 10_000;
pub const MAX_TABLE_COLS: usize = 200;
pub const MAX_TABLE_CELLS: usize = 100_000;
pub const MAX_JSON_DEPTH: usize = 64;
pub const MAX_HEX_PREVIEW_BYTES: usize = 2_048;
pub const MAX_EXPORT_BYTES: u64 = MAX_RAW_SERVE_BYTES;
pub const MAX_CONFLICT_AUTO_RETRIES: u8 = 1;
pub const VISIBLE_TABLE_ROWS_PER_PAGE: usize = 200;
pub const VISIBLE_CODE_LINES_PER_PAGE: usize = 500;

static NEXT_VIEWER_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExecutableApprovalKey {
    pub project_id: String,
    pub path: String,
    pub etag: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileViewerTab {
    #[default]
    Preview,
    Source,
    Table,
    Hex,
}

pub fn default_tab_for_kind(kind: ViewerKind) -> FileViewerTab {
    match kind {
        ViewerKind::Csv | ViewerKind::Json => FileViewerTab::Table,
        ViewerKind::Code | ViewerKind::Executable => FileViewerTab::Source,
        ViewerKind::Binary => FileViewerTab::Hex,
        ViewerKind::Html
        | ViewerKind::Svg
        | ViewerKind::Markdown
        | ViewerKind::Image
        | ViewerKind::Pdf
        | ViewerKind::Audio
        | ViewerKind::Video => FileViewerTab::Preview,
    }
}

pub fn should_open_media_lightbox(
    viewer_request_generation: u64,
    message_request_generation: u64,
    load_state: &FileViewerLoadState,
) -> bool {
    viewer_request_generation == message_request_generation
        && !matches!(
            load_state,
            FileViewerLoadState::Revoked | FileViewerLoadState::Idle
        )
}

pub fn should_accept_open_request(
    viewer_request_generation: u64,
    message_request_generation: u64,
    load_state: &FileViewerLoadState,
) -> bool {
    viewer_request_generation == message_request_generation
        && !matches!(
            load_state,
            FileViewerLoadState::Revoked | FileViewerLoadState::Idle
        )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRequestContext {
    pub from_lightbox: bool,
    pub expected_generation: u64,
    pub expected_project_id: String,
    pub expected_path: String,
    pub expected_etag: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportPlan {
    WriteNow {
        name: String,
        bytes: Vec<u8>,
        ctx: ExportRequestContext,
    },
    FetchFull {
        project_id: String,
        path: String,
        etag: String,
        max_bytes: u64,
        generation: u64,
    },
    Blocked,
}

#[derive(Debug, Clone, Copy)]
pub struct ExportTargetState<'a> {
    pub is_open: bool,
    pub is_revoked: bool,
    pub current_generation: u64,
    pub current_project_id: Option<&'a str>,
    pub current_path: Option<&'a str>,
    pub current_etag: Option<&'a str>,
    pub allow_export: bool,
    pub is_executable: bool,
}

pub fn can_complete_export(ctx: &ExportRequestContext, current: &ExportTargetState<'_>) -> bool {
    current.is_open
        && !current.is_revoked
        && current.allow_export
        && !current.is_executable
        && current.current_generation == ctx.expected_generation
        && current.current_project_id == Some(ctx.expected_project_id.as_str())
        && current.current_path == Some(ctx.expected_path.as_str())
        && current
            .current_etag
            .is_some_and(|cur| etags_match_strict(cur, &ctx.expected_etag))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingFileAction {
    QuickLook,
    Export,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevocationAction {
    None,
    WipeAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionConflictAction {
    None,
    RefetchMeta { project_id: String, path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TempFileError {
    BlockedKind,
    InvalidName,
    Invalidated,
    Io(String),
}

#[derive(Debug)]
pub struct TempFileRegistry {
    viewer_id: u64,
    cleanup_epoch: Arc<AtomicU64>,
    root_dir: Arc<Mutex<Option<PathBuf>>>,
    files: Arc<Mutex<Vec<PathBuf>>>,
}

impl Default for TempFileRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl TempFileRegistry {
    pub fn new() -> Self {
        Self {
            viewer_id: NEXT_VIEWER_INSTANCE_ID.fetch_add(1, Ordering::Relaxed),
            cleanup_epoch: Arc::new(AtomicU64::new(0)),
            root_dir: Arc::new(Mutex::new(None)),
            files: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn current_epoch(&self) -> u64 {
        self.cleanup_epoch.load(Ordering::SeqCst)
    }

    pub fn tracked_file_count(&self) -> usize {
        self.files.lock().map(|list| list.len()).unwrap_or(0)
    }

    pub fn write_preview_copy(
        &self,
        kind: ViewerKind,
        is_executable: bool,
        mime_type: &str,
        file_name: &str,
        bytes: &[u8],
        expected_epoch: u64,
    ) -> Result<PathBuf, TempFileError> {
        if is_executable
            || matches!(
                kind,
                ViewerKind::Executable | ViewerKind::Html | ViewerKind::Svg
            )
        {
            return Err(TempFileError::BlockedKind);
        }
        let safe_name =
            sanitize_temp_filename(kind, mime_type, file_name).ok_or(TempFileError::InvalidName)?;
        if self.current_epoch() != expected_epoch {
            return Err(TempFileError::Invalidated);
        }
        let dir = self.ensure_root_dir(expected_epoch)?;
        let target = dir.join(format!("{}-{safe_name}", self.tracked_file_count()));
        if self.current_epoch() != expected_epoch {
            return Err(TempFileError::Invalidated);
        }
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&target)
            .map_err(|err| TempFileError::Io(err.to_string()))?;
        file.write_all(bytes)
            .map_err(|err| TempFileError::Io(err.to_string()))?;
        drop(file);
        if self.current_epoch() != expected_epoch {
            let _ = fs::remove_file(&target);
            return Err(TempFileError::Invalidated);
        }
        if let Ok(mut list) = self.files.lock() {
            list.push(target.clone());
        }
        if self.current_epoch() != expected_epoch {
            let _ = fs::remove_file(&target);
            if let Ok(mut list) = self.files.lock() {
                list.retain(|p| p != &target);
            }
            return Err(TempFileError::Invalidated);
        }
        Ok(target)
    }

    #[cfg(test)]
    pub fn root_dir_path(&self) -> Option<PathBuf> {
        self.root_dir.lock().ok().and_then(|slot| slot.clone())
    }

    fn ensure_root_dir(&self, expected_epoch: u64) -> Result<PathBuf, TempFileError> {
        let mut slot = self
            .root_dir
            .lock()
            .map_err(|_| TempFileError::Invalidated)?;
        if let Some(existing) = slot.as_ref() {
            if self.current_epoch() != expected_epoch {
                return Err(TempFileError::Invalidated);
            }
            return Ok(existing.clone());
        }
        let nonce = random_hex_nonce()?;
        let path = std::env::temp_dir().join(format!(
            "af-fv-{}-{}-{nonce}",
            std::process::id(),
            self.viewer_id
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&path)
            .map_err(|err| TempFileError::Io(err.to_string()))?;
        if self.current_epoch() != expected_epoch {
            let _ = fs::remove_dir_all(&path);
            return Err(TempFileError::Invalidated);
        }
        *slot = Some(path.clone());
        Ok(path)
    }

    pub fn cleanup_all(&self) {
        self.cleanup_epoch.fetch_add(1, Ordering::SeqCst);
        let paths = self
            .files
            .lock()
            .map(|mut list| std::mem::take(&mut *list))
            .unwrap_or_default();
        for path in paths {
            let _ = fs::remove_file(path);
        }
        let dir = self.root_dir.lock().ok().and_then(|mut slot| slot.take());
        if let Some(dir_path) = dir {
            let _ = fs::remove_dir_all(dir_path);
        }
    }
}

impl Drop for TempFileRegistry {
    fn drop(&mut self) {
        self.cleanup_all();
    }
}

fn random_hex_nonce() -> Result<String, TempFileError> {
    use ring::rand::{SecureRandom, SystemRandom};
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes)
        .map_err(|_| TempFileError::Io("secure random unavailable".to_string()))?;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(hex)
}

fn safe_temp_extension(kind: ViewerKind, mime_type: &str, file_name: &str) -> &'static str {
    let mime = mime_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase())
        .unwrap_or_default();
    match kind {
        ViewerKind::Pdf => ".pdf",
        ViewerKind::Image => match mime.as_str() {
            "image/jpeg" | "image/jpg" => ".jpg",
            "image/webp" => ".webp",
            "image/gif" => ".gif",
            "image/png" => ".png",
            _ => match ext.as_str() {
                "jpg" | "jpeg" => ".jpg",
                "webp" => ".webp",
                "gif" => ".gif",
                _ => ".png",
            },
        },
        ViewerKind::Audio => match mime.as_str() {
            "audio/wav" | "audio/x-wav" => ".wav",
            "audio/mp4" | "audio/m4a" | "audio/x-m4a" => ".m4a",
            "audio/ogg" => ".ogg",
            "audio/flac" => ".flac",
            "audio/mpeg" | "audio/mp3" => ".mp3",
            _ => match ext.as_str() {
                "wav" => ".wav",
                "m4a" => ".m4a",
                "ogg" => ".ogg",
                "flac" => ".flac",
                "mp3" => ".mp3",
                _ => ".bin",
            },
        },
        ViewerKind::Video => match mime.as_str() {
            "video/webm" => ".webm",
            "video/quicktime" => ".mov",
            "video/mp4" => ".mp4",
            _ => match ext.as_str() {
                "webm" => ".webm",
                "mov" => ".mov",
                _ => ".mp4",
            },
        },
        ViewerKind::Csv => ".csv",
        ViewerKind::Json => ".json",
        ViewerKind::Markdown => ".md",
        ViewerKind::Code => ".txt",
        ViewerKind::Binary | ViewerKind::Html | ViewerKind::Svg | ViewerKind::Executable => ".bin",
    }
}

fn sanitize_temp_filename(kind: ViewerKind, mime_type: &str, name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() || base == "." || base == ".." {
        return None;
    }
    let stem: String = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .take(48)
        .collect();
    let trimmed = stem.trim_matches('_');
    let final_stem = if trimmed.is_empty() { "file" } else { trimmed };
    let ext = safe_temp_extension(kind, mime_type, base);
    Some(format!("{final_stem}{ext}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTable {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub column_count: usize,
    pub truncated: bool,
}

pub fn parse_delimited_table(input: &str, delimiter: char) -> ParsedTable {
    let content = input.strip_prefix('\u{feff}').unwrap_or(input);
    let max_raw_rows = MAX_TABLE_ROWS.saturating_add(1);
    let mut raw_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_field = String::new();
    let mut in_quotes = false;
    let mut at_field_start = true;
    let mut skipping_extra_cols = false;
    let mut truncated = false;
    let mut chars = content.chars().peekable();
    let mut saw_any_char = false;

    while let Some(ch) = chars.next() {
        saw_any_char = true;
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    if !skipping_extra_cols {
                        current_field.push('"');
                    }
                    let _ = chars.next();
                } else {
                    in_quotes = false;
                }
            } else if !skipping_extra_cols {
                current_field.push(ch);
            }
            continue;
        }
        if ch == '"' && at_field_start {
            in_quotes = true;
            at_field_start = false;
            continue;
        }
        if ch == delimiter {
            if current_row.len() >= MAX_TABLE_COLS {
                truncated = true;
                skipping_extra_cols = true;
                current_field.clear();
            } else {
                current_row.push(std::mem::take(&mut current_field));
            }
            at_field_start = true;
            continue;
        }
        if ch == '\r' || ch == '\n' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            if current_row.len() >= MAX_TABLE_COLS {
                truncated = true;
                current_field.clear();
            } else {
                current_row.push(std::mem::take(&mut current_field));
            }
            skipping_extra_cols = false;
            at_field_start = true;
            if raw_rows.len() >= max_raw_rows {
                truncated = true;
                current_row.clear();
                break;
            }
            raw_rows.push(std::mem::take(&mut current_row));
            continue;
        }
        at_field_start = false;
        if !skipping_extra_cols {
            current_field.push(ch);
        }
    }

    if saw_any_char && (!current_field.is_empty() || !current_row.is_empty()) {
        if raw_rows.len() >= max_raw_rows {
            truncated = true;
        } else {
            if current_row.len() >= MAX_TABLE_COLS {
                truncated = true;
            } else {
                current_row.push(current_field);
            }
            raw_rows.push(current_row);
        }
    }

    if raw_rows.is_empty() {
        return ParsedTable {
            columns: Vec::new(),
            rows: Vec::new(),
            column_count: 0,
            truncated,
        };
    }

    let mut column_count = raw_rows.iter().map(Vec::len).max().unwrap_or(0);
    if column_count > MAX_TABLE_COLS {
        column_count = MAX_TABLE_COLS;
        truncated = true;
    }

    let first_row = raw_rows.remove(0);
    let mut columns = Vec::with_capacity(column_count);
    for idx in 0..column_count {
        if let Some(name) = first_row.get(idx) {
            columns.push(name.clone());
        } else {
            columns.push(format!("col_{}", idx + 1));
        }
    }

    let mut rows = raw_rows;
    if rows.len() > MAX_TABLE_ROWS {
        rows.truncate(MAX_TABLE_ROWS);
        truncated = true;
    }
    if column_count > 0 {
        let max_rows_by_cells = MAX_TABLE_CELLS / column_count;
        if rows.len() > max_rows_by_cells {
            rows.truncate(max_rows_by_cells);
            truncated = true;
        }
    }
    for row in &mut rows {
        if row.len() > column_count {
            row.truncate(column_count);
            truncated = true;
        } else if row.len() < column_count {
            row.resize(column_count, String::new());
        }
    }

    ParsedTable {
        columns,
        rows,
        column_count,
        truncated,
    }
}

fn json_depth(value: &Value, depth: usize) -> usize {
    if depth > MAX_JSON_DEPTH {
        return depth;
    }
    match value {
        Value::Array(items) => items
            .iter()
            .map(|v| json_depth(v, depth + 1))
            .max()
            .unwrap_or(depth + 1),
        Value::Object(map) => map
            .values()
            .map(|v| json_depth(v, depth + 1))
            .max()
            .unwrap_or(depth + 1),
        _ => depth,
    }
}

pub fn format_json_pretty(input: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(input).map_err(|err| err.to_string())?;
    if json_depth(&value, 0) > MAX_JSON_DEPTH {
        return Err("JSON depth limit exceeded".to_string());
    }
    serde_json::to_string_pretty(&value).map_err(|err| err.to_string())
}

fn format_json_cell(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn parse_json_table(input: &str) -> Option<ParsedTable> {
    let value: Value = serde_json::from_str(input).ok()?;
    if json_depth(&value, 0) > MAX_JSON_DEPTH {
        return None;
    }
    let Value::Array(items) = value else {
        return None;
    };
    if items.is_empty() || !items.iter().all(Value::is_object) {
        return None;
    }

    let mut columns: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut truncated = false;

    for item in items.iter().take(MAX_TABLE_ROWS) {
        if let Value::Object(map) = item {
            for key in map.keys() {
                if seen.insert(key.clone()) {
                    if columns.len() >= MAX_TABLE_COLS {
                        truncated = true;
                        break;
                    }
                    columns.push(key.clone());
                }
            }
        }
        if truncated {
            break;
        }
    }

    let column_count = columns.len();
    if column_count == 0 {
        return None;
    }

    let mut rows = Vec::new();
    let mut total_cells = 0usize;
    for (idx, item) in items.iter().enumerate() {
        if idx >= MAX_TABLE_ROWS {
            truncated = true;
            break;
        }
        if total_cells.saturating_add(column_count) > MAX_TABLE_CELLS {
            truncated = true;
            break;
        }
        let Value::Object(map) = item else {
            continue;
        };
        let row: Vec<String> = columns
            .iter()
            .map(|col| map.get(col).map(format_json_cell).unwrap_or_default())
            .collect();
        total_cells += row.len();
        rows.push(row);
    }

    Some(ParsedTable {
        columns,
        rows,
        column_count,
        truncated,
    })
}

pub fn split_code_lines(input: &str) -> Vec<String> {
    let content = input.strip_prefix('\u{feff}').unwrap_or(input);
    content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_string())
        .collect()
}

pub fn format_hex_dump(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let mut out = String::new();
    for (row_idx, chunk) in slice.chunks(16).enumerate() {
        let offset = row_idx * 16;
        out.push_str(&format!("{offset:08x}  "));
        for i in 0..16 {
            if let Some(byte) = chunk.get(i) {
                out.push_str(&format!("{byte:02x} "));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push(' ');
        for &byte in chunk {
            let ch = if (0x20..=0x7e).contains(&byte) {
                byte as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
use desk_protocol::file_viewer::is_safe_external_url;

pub fn is_executable_file(meta: &FileMetaResponse) -> bool {
    is_executable_meta(meta)
}

pub fn can_export_file(meta: &FileMetaResponse, allow_export: bool) -> bool {
    allow_export && !is_executable_file(meta) && meta.size_bytes <= MAX_EXPORT_BYTES
}

pub fn can_quicklook_preview(meta: &FileMetaResponse, allow_export: bool) -> bool {
    meta.previewable
        && allow_export
        && !is_executable_file(meta)
        && matches!(
            meta.viewer_kind,
            ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video
        )
        && meta.size_bytes <= meta.viewer_kind.max_preview_bytes()
}

pub fn decode_raster_preview_bytes(bytes: &[u8]) -> Result<Arc<RenderImage>, String> {
    if bytes.len() as u64 > MAX_IMAGE_PREVIEW_BYTES {
        return Err("이미지 크기가 20 MiB 제한을 넘었어요".to_string());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|err| err.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(crate::media_preview::MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(crate::media_preview::MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(crate::media_preview::MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);
    let mut rgba = reader.decode().map_err(|err| err.to_string())?.into_rgba8();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let frame = image::Frame::new(rgba);
    Ok(Arc::new(RenderImage::new(vec![frame])))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileViewerLoadState {
    Idle,
    LoadingMeta,
    LoadingBody,
    AwaitingExecutableApproval,
    Ready,
    Revoked,
    Conflict,
    Failed(String),
}

#[derive(Debug)]
pub struct FileViewerState {
    pub project_id: Option<String>,
    pub path: Option<String>,
    pub meta: Option<FileMetaResponse>,
    pub active_etag: Option<String>,
    pub request_generation: u64,
    pub gallery_generation: u64,
    pub conflict_retry_count: u8,
    pub gallery_conflict_retry_count: u8,
    pub load_state: FileViewerLoadState,
    pub active_tab: FileViewerTab,
    pub table_page: usize,
    pub code_page: usize,
    pub raw_bytes: Option<Vec<u8>>,
    pub raw_bytes_is_complete: bool,
    pub text_content: Option<String>,
    pub sanitized_preview: Option<String>,
    pub decoded_image: Option<Arc<RenderImage>>,
    pub gallery: Option<GalleryResponse>,
    pub allow_export: bool,
    pub pending_action: Option<PendingFileAction>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    executable_approvals: HashSet<ExecutableApprovalKey>,
    source_raw_in_flight: bool,
    pub temp_files: TempFileRegistry,
}

impl Default for FileViewerState {
    fn default() -> Self {
        Self::new(true)
    }
}

impl FileViewerState {
    pub fn new(allow_export: bool) -> Self {
        Self {
            project_id: None,
            path: None,
            meta: None,
            active_etag: None,
            request_generation: 0,
            gallery_generation: 0,
            conflict_retry_count: 0,
            gallery_conflict_retry_count: 0,
            load_state: FileViewerLoadState::Idle,
            active_tab: FileViewerTab::Preview,
            table_page: 0,
            code_page: 0,
            raw_bytes: None,
            raw_bytes_is_complete: false,
            text_content: None,
            sanitized_preview: None,
            decoded_image: None,
            gallery: None,
            allow_export,
            pending_action: None,
            status_message: None,
            error_message: None,
            executable_approvals: HashSet::new(),
            source_raw_in_flight: false,
            temp_files: TempFileRegistry::new(),
        }
    }

    pub fn begin_open(&mut self, project_id: String, path: String) -> u64 {
        self.conflict_retry_count = 0;
        self.begin_open_inner(project_id, path, true)
    }

    pub fn begin_conflict_refetch(&mut self, project_id: String, path: String) -> u64 {
        self.begin_open_inner(project_id, path, false)
    }

    fn begin_open_inner(
        &mut self,
        project_id: String,
        path: String,
        reset_gallery_retry: bool,
    ) -> u64 {
        let project_changed = self.project_id.as_deref() != Some(project_id.as_str());
        if project_changed {
            self.executable_approvals.clear();
            self.gallery = None;
            self.gallery_conflict_retry_count = 0;
        } else if reset_gallery_retry {
            self.gallery_conflict_retry_count = 0;
        }
        self.request_generation = self.request_generation.saturating_add(1);
        self.gallery_generation = self.gallery_generation.wrapping_add(1);
        self.source_raw_in_flight = false;
        self.temp_files.cleanup_all();
        self.project_id = Some(project_id);
        self.path = Some(path);
        self.meta = None;
        self.active_etag = None;
        self.raw_bytes = None;
        self.raw_bytes_is_complete = false;
        self.text_content = None;
        self.sanitized_preview = None;
        self.decoded_image = None;
        self.pending_action = None;
        self.status_message = None;
        self.error_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.load_state = FileViewerLoadState::LoadingMeta;
        self.active_tab = FileViewerTab::Preview;
        self.request_generation
    }

    pub fn begin_gallery(&mut self) -> u64 {
        self.gallery_generation = self.gallery_generation.wrapping_add(1);
        self.gallery_generation
    }

    pub fn is_executable_approved(&self, project_id: &str, meta: &FileMetaResponse) -> bool {
        if !is_strong_etag(&meta.etag) {
            return false;
        }
        self.executable_approvals.contains(&ExecutableApprovalKey {
            project_id: project_id.to_string(),
            path: meta.path.clone(),
            etag: meta.etag.trim().to_string(),
        })
    }

    pub fn approve_current_executable(
        &mut self,
        expected_project_id: &str,
        expected_path: &str,
        expected_etag: &str,
    ) -> bool {
        let (Some(project_id), Some(meta)) = (self.project_id.clone(), self.meta.clone()) else {
            return false;
        };
        if project_id != expected_project_id
            || self.path.as_deref() != Some(expected_path)
            || meta.path != expected_path
            || !etags_match_strict(expected_etag, &meta.etag)
            || self
                .active_etag
                .as_deref()
                .is_none_or(|cur| !etags_match_strict(cur, expected_etag))
        {
            return false;
        }
        if !is_executable_file(&meta) || !is_strong_etag(&meta.etag) {
            return false;
        }
        if meta.size_bytes > MAX_EXECUTABLE_SOURCE_BYTES {
            let msg = "실행 파일 크기가 1 MiB를 넘어 내용을 표시할 수 없어요".to_string();
            self.load_state = FileViewerLoadState::Failed(msg.clone());
            self.error_message = Some(msg);
            return false;
        }
        self.executable_approvals.insert(ExecutableApprovalKey {
            project_id,
            path: meta.path,
            etag: meta.etag.trim().to_string(),
        });
        self.source_raw_in_flight = true;
        self.load_state = FileViewerLoadState::LoadingBody;
        true
    }

    pub fn can_fetch_raw(&self, meta: &FileMetaResponse) -> bool {
        if !is_strong_etag(&meta.etag) {
            return false;
        }
        if is_executable_file(meta) {
            return false;
        }
        meta.previewable || meta.viewer_kind == ViewerKind::Binary
    }

    pub fn can_read_executable_source(&self, project_id: &str, meta: &FileMetaResponse) -> bool {
        is_executable_file(meta)
            && is_strong_etag(&meta.etag)
            && meta.size_bytes <= MAX_EXECUTABLE_SOURCE_BYTES
            && self.is_executable_approved(project_id, meta)
    }

    pub fn select_tab_source_request(
        &mut self,
        tab: FileViewerTab,
    ) -> Option<(String, String, String, u64, u64, bool)> {
        if let (Some(pid), Some(meta)) = (self.project_id.clone(), self.meta.clone()) {
            let is_exec = is_executable_file(&meta);
            if is_exec && !self.is_executable_approved(&pid, &meta) {
                self.load_state = FileViewerLoadState::AwaitingExecutableApproval;
                return None;
            }
            self.active_tab = tab;
            self.code_page = 0;
            self.table_page = 0;
            if tab == FileViewerTab::Source {
                return self.take_source_tab_raw_request();
            }
            return None;
        }
        self.active_tab = tab;
        self.code_page = 0;
        self.table_page = 0;
        None
    }

    pub fn take_source_tab_raw_request(
        &mut self,
    ) -> Option<(String, String, String, u64, u64, bool)> {
        let (Some(pid), Some(meta)) = (self.project_id.clone(), self.meta.clone()) else {
            return None;
        };
        let is_exec = is_executable_file(&meta);
        if is_exec && !self.is_executable_approved(&pid, &meta) {
            self.load_state = FileViewerLoadState::AwaitingExecutableApproval;
            return None;
        }
        if self.active_tab != FileViewerTab::Source
            || self.text_content.is_some()
            || self.source_raw_in_flight
            || !matches!(
                self.load_state,
                FileViewerLoadState::Ready | FileViewerLoadState::LoadingBody
            )
            || !matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg)
            || !is_strong_etag(&meta.etag)
        {
            return None;
        }
        if is_exec {
            if self.can_read_executable_source(&pid, &meta) {
                self.source_raw_in_flight = true;
                return Some((
                    pid,
                    meta.path,
                    meta.etag,
                    MAX_EXECUTABLE_SOURCE_BYTES,
                    self.request_generation,
                    true,
                ));
            }
            self.load_state = FileViewerLoadState::AwaitingExecutableApproval;
            return None;
        }
        if meta.previewable {
            self.source_raw_in_flight = true;
            return Some((
                pid,
                meta.path,
                meta.etag,
                meta.max_preview_bytes.min(MAX_SVG_PREVIEW_BYTES),
                self.request_generation,
                false,
            ));
        }
        None
    }

    pub fn export_target_state(&self) -> ExportTargetState<'_> {
        ExportTargetState {
            is_open: self.load_state == FileViewerLoadState::Ready,
            is_revoked: self.load_state == FileViewerLoadState::Revoked,
            current_generation: self.request_generation,
            current_project_id: self.project_id.as_deref(),
            current_path: self.path.as_deref(),
            current_etag: self.active_etag.as_deref(),
            allow_export: self.allow_export,
            is_executable: self.meta.as_ref().is_some_and(is_executable_file),
        }
    }

    pub fn plan_export(&mut self) -> ExportPlan {
        let (Some(pid), Some(meta)) = (self.project_id.clone(), self.meta.clone()) else {
            return ExportPlan::Blocked;
        };
        if self.load_state != FileViewerLoadState::Ready
            || !can_export_file(&meta, self.allow_export)
            || !is_strong_etag(&meta.etag)
        {
            return ExportPlan::Blocked;
        }
        if self.raw_bytes_is_complete
            && let Some(bytes) = self.raw_bytes.clone()
        {
            return ExportPlan::WriteNow {
                name: meta.name,
                bytes,
                ctx: ExportRequestContext {
                    from_lightbox: false,
                    expected_generation: self.request_generation,
                    expected_project_id: pid,
                    expected_path: meta.path,
                    expected_etag: meta.etag,
                },
            };
        }
        if matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg)
            && let Some(text) = self.text_content.as_ref()
            && text.len() as u64 == meta.size_bytes
        {
            return ExportPlan::WriteNow {
                name: meta.name,
                bytes: text.as_bytes().to_vec(),
                ctx: ExportRequestContext {
                    from_lightbox: false,
                    expected_generation: self.request_generation,
                    expected_project_id: pid,
                    expected_path: meta.path,
                    expected_etag: meta.etag,
                },
            };
        }
        self.pending_action = Some(PendingFileAction::Export);
        self.status_message = Some("파일을 불러오는 중이에요...".to_string());
        self.error_message = None;
        ExportPlan::FetchFull {
            project_id: pid,
            path: meta.path,
            etag: meta.etag,
            max_bytes: meta.size_bytes.max(1).min(MAX_EXPORT_BYTES),
            generation: self.request_generation,
        }
    }

    pub fn apply_meta_result(
        &mut self,
        generation: u64,
        result: Result<FileMetaResponse, FileViewerClientError>,
    ) -> (RevocationAction, VersionConflictAction) {
        if let Err(ref err) = result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, VersionConflictAction::None);
        }
        if generation != self.request_generation {
            return (RevocationAction::None, VersionConflictAction::None);
        }
        match result {
            Ok(meta) => {
                if !is_strong_etag(&meta.etag) {
                    self.active_etag = None;
                    self.meta = None;
                    self.load_state =
                        FileViewerLoadState::Failed("유효하지 않은 파일 버전 정보예요".to_string());
                    self.error_message = Some("유효하지 않은 파일 버전 정보예요".to_string());
                    return (RevocationAction::None, VersionConflictAction::None);
                }
                let etag = meta.etag.trim().to_string();
                let is_exec = is_executable_file(&meta);
                let approved = self
                    .project_id
                    .as_deref()
                    .is_some_and(|pid| self.is_executable_approved(pid, &meta));
                self.active_etag = Some(etag);
                self.active_tab = default_tab_for_kind(meta.viewer_kind);
                self.table_page = 0;
                self.code_page = 0;
                self.status_message = None;
                self.meta = Some(meta.clone());
                self.error_message = None;
                self.raw_bytes = None;
                self.raw_bytes_is_complete = false;
                self.text_content = None;
                self.sanitized_preview = None;
                self.decoded_image = None;
                self.source_raw_in_flight = false;
                if meta.viewer_kind != ViewerKind::Image {
                    self.gallery = None;
                }
                if is_exec && !approved {
                    self.load_state = FileViewerLoadState::AwaitingExecutableApproval;
                } else if is_exec && meta.size_bytes > MAX_EXECUTABLE_SOURCE_BYTES {
                    let msg = "실행 파일 크기가 1 MiB를 넘어 내용을 표시할 수 없어요".to_string();
                    self.load_state = FileViewerLoadState::Failed(msg.clone());
                    self.error_message = Some(msg);
                } else if matches!(
                    meta.viewer_kind,
                    ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video
                ) {
                    self.conflict_retry_count = 0;
                    self.load_state = FileViewerLoadState::Ready;
                } else if meta.viewer_kind == ViewerKind::Binary {
                    if meta.size_bytes == 0 {
                        self.conflict_retry_count = 0;
                        self.raw_bytes = Some(Vec::new());
                        self.raw_bytes_is_complete = true;
                        self.load_state = FileViewerLoadState::Ready;
                    } else {
                        self.load_state = FileViewerLoadState::LoadingBody;
                    }
                } else if !meta.previewable && !is_exec {
                    self.conflict_retry_count = 0;
                    self.load_state = FileViewerLoadState::Ready;
                } else {
                    self.load_state = FileViewerLoadState::LoadingBody;
                }
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(err) if err.is_version_conflict() => {
                let action = self.handle_version_conflict();
                (RevocationAction::None, action)
            }
            Err(err) => {
                self.source_raw_in_flight = false;
                self.load_state = FileViewerLoadState::Failed(err.to_string());
                self.error_message = Some(err.to_string());
                (RevocationAction::None, VersionConflictAction::None)
            }
        }
    }

    #[cfg(test)]
    pub fn apply_raw_result(
        &mut self,
        generation: u64,
        expected_etag: &str,
        bytes_result: Result<(String, Vec<u8>), FileViewerClientError>,
    ) -> (RevocationAction, VersionConflictAction) {
        self.apply_raw_result_with_range(generation, expected_etag, bytes_result, false)
    }

    pub fn apply_raw_result_and_take_pending(
        &mut self,
        generation: u64,
        expected_etag: &str,
        bytes_result: Result<(String, Vec<u8>), FileViewerClientError>,
        is_range_request: bool,
    ) -> (
        RevocationAction,
        VersionConflictAction,
        Option<PendingFileAction>,
    ) {
        let was_current = generation == self.request_generation;
        let (rev, conflict) = self.apply_raw_result_with_range(
            generation,
            expected_etag,
            bytes_result,
            is_range_request,
        );
        let action = if was_current
            && rev == RevocationAction::None
            && conflict == VersionConflictAction::None
            && self.load_state == FileViewerLoadState::Ready
        {
            match self.pending_action.take() {
                Some(PendingFileAction::Export) if !self.raw_bytes_is_complete => {
                    self.status_message = None;
                    self.error_message =
                        Some("파일 전체를 불러오지 못해 내보내기를 완료할 수 없어요.".to_string());
                    None
                }
                Some(PendingFileAction::QuickLook) if !self.raw_bytes_is_complete => {
                    self.status_message = None;
                    self.error_message =
                        Some("파일 전체를 불러오지 못해 미리보기를 열 수 없어요.".to_string());
                    None
                }
                Some(other) => {
                    self.status_message = None;
                    Some(other)
                }
                None => None,
            }
        } else {
            None
        };
        (rev, conflict, action)
    }

    pub fn apply_raw_result_with_range(
        &mut self,
        generation: u64,
        expected_etag: &str,
        bytes_result: Result<(String, Vec<u8>), FileViewerClientError>,
        is_range_request: bool,
    ) -> (RevocationAction, VersionConflictAction) {
        if let Err(ref err) = bytes_result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, VersionConflictAction::None);
        }
        if generation != self.request_generation {
            return (RevocationAction::None, VersionConflictAction::None);
        }
        match bytes_result {
            Ok((response_etag, bytes)) => {
                if !etags_match_strict(expected_etag, &response_etag)
                    || self
                        .active_etag
                        .as_deref()
                        .is_none_or(|cur| !etags_match_strict(cur, &response_etag))
                {
                    let action = self.handle_version_conflict();
                    return (RevocationAction::None, action);
                }
                let Some(meta) = self.meta.clone() else {
                    self.source_raw_in_flight = false;
                    return (RevocationAction::None, VersionConflictAction::None);
                };
                if is_executable_file(&meta) {
                    self.source_raw_in_flight = false;
                    let approved = self
                        .project_id
                        .as_deref()
                        .is_some_and(|pid| self.is_executable_approved(pid, &meta));
                    if !approved {
                        self.load_state = FileViewerLoadState::AwaitingExecutableApproval;
                        return (RevocationAction::None, VersionConflictAction::None);
                    }
                    match validate_executable_source_bytes(&bytes) {
                        Ok(text) => {
                            self.text_content = Some(text);
                            self.raw_bytes = None;
                            self.raw_bytes_is_complete = false;
                            self.active_tab = FileViewerTab::Source;
                            self.conflict_retry_count = 0;
                            self.load_state = FileViewerLoadState::Ready;
                        }
                        Err(err) => {
                            self.text_content = None;
                            self.raw_bytes = None;
                            self.raw_bytes_is_complete = false;
                            self.load_state = FileViewerLoadState::Failed(err.to_string());
                            self.error_message = Some(err.to_string());
                        }
                    }
                    return (RevocationAction::None, VersionConflictAction::None);
                }
                if meta.viewer_kind == ViewerKind::Image {
                    match decode_raster_preview_bytes(&bytes) {
                        Ok(img_handle) => {
                            self.raw_bytes_is_complete =
                                !is_range_request && bytes.len() as u64 == meta.size_bytes;
                            self.decoded_image = Some(img_handle);
                            self.raw_bytes = Some(bytes);
                            self.conflict_retry_count = 0;
                            self.load_state = FileViewerLoadState::Ready;
                        }
                        Err(msg) => {
                            self.decoded_image = None;
                            self.raw_bytes = None;
                            self.raw_bytes_is_complete = false;
                            self.load_state = FileViewerLoadState::Failed(msg.clone());
                            self.error_message = Some(msg);
                        }
                    }
                    return (RevocationAction::None, VersionConflictAction::None);
                }
                if matches!(
                    meta.viewer_kind,
                    ViewerKind::Code
                        | ViewerKind::Markdown
                        | ViewerKind::Json
                        | ViewerKind::Csv
                        | ViewerKind::Html
                        | ViewerKind::Svg
                ) {
                    let is_export_full = self.pending_action == Some(PendingFileAction::Export)
                        && matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg)
                        && !is_range_request;
                    if !is_export_full
                        && matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg)
                    {
                        self.source_raw_in_flight = false;
                    }
                    let cap = if is_export_full {
                        MAX_EXPORT_BYTES
                    } else if meta.viewer_kind == ViewerKind::Svg {
                        MAX_SVG_PREVIEW_BYTES
                    } else {
                        MAX_TEXT_PREVIEW_BYTES
                    };
                    if bytes.len() as u64 > cap {
                        let msg = "파일 크기가 미리보기 제한을 넘었어요".to_string();
                        self.pending_action = None;
                        self.status_message = None;
                        self.load_state = FileViewerLoadState::Failed(msg.clone());
                        self.error_message = Some(msg);
                        return (RevocationAction::None, VersionConflictAction::None);
                    }
                    let complete = !is_range_request && bytes.len() as u64 == meta.size_bytes;
                    if is_export_full {
                        self.raw_bytes_is_complete = complete;
                        self.raw_bytes = Some(bytes);
                        self.conflict_retry_count = 0;
                        self.load_state = FileViewerLoadState::Ready;
                        return (RevocationAction::None, VersionConflictAction::None);
                    }
                    if let Ok(text) = String::from_utf8(bytes.clone()) {
                        self.text_content = Some(text);
                        if !matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg) {
                            self.raw_bytes_is_complete = complete;
                            self.raw_bytes = Some(bytes);
                        }
                        self.conflict_retry_count = 0;
                        self.load_state = FileViewerLoadState::Ready;
                    } else {
                        let msg = "UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string();
                        self.load_state = FileViewerLoadState::Failed(msg.clone());
                        self.error_message = Some(msg);
                    }
                    return (RevocationAction::None, VersionConflictAction::None);
                }
                if meta.viewer_kind == ViewerKind::Pdf
                    && self.pending_action != Some(PendingFileAction::Export)
                    && bytes.len() as u64 > MAX_PDF_PREVIEW_BYTES
                {
                    let msg = "PDF 미리보기 크기 제한을 넘었어요".to_string();
                    self.pending_action = None;
                    self.status_message = None;
                    self.load_state = FileViewerLoadState::Failed(msg.clone());
                    self.error_message = Some(msg);
                    return (RevocationAction::None, VersionConflictAction::None);
                }
                self.raw_bytes_is_complete = if meta.viewer_kind == ViewerKind::Binary {
                    bytes.len() as u64 == meta.size_bytes
                } else {
                    !is_range_request && bytes.len() as u64 == meta.size_bytes
                };
                self.raw_bytes = Some(bytes);
                self.conflict_retry_count = 0;
                self.load_state = FileViewerLoadState::Ready;
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(err) if err.is_version_conflict() => {
                let action = self.handle_version_conflict();
                (RevocationAction::None, action)
            }
            Err(err) => {
                self.source_raw_in_flight = false;
                self.pending_action = None;
                self.status_message = None;
                self.load_state = FileViewerLoadState::Failed(err.to_string());
                self.error_message = Some(err.to_string());
                (RevocationAction::None, VersionConflictAction::None)
            }
        }
    }

    pub fn apply_preview_result(
        &mut self,
        generation: u64,
        expected_etag: &str,
        result: Result<(String, String), FileViewerClientError>,
    ) -> (RevocationAction, VersionConflictAction) {
        if let Err(ref err) = result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, VersionConflictAction::None);
        }
        if generation != self.request_generation {
            return (RevocationAction::None, VersionConflictAction::None);
        }
        match result {
            Ok((response_etag, sanitized)) => {
                if !etags_match_strict(expected_etag, &response_etag)
                    || self
                        .active_etag
                        .as_deref()
                        .is_none_or(|cur| !etags_match_strict(cur, &response_etag))
                {
                    let action = self.handle_version_conflict();
                    return (RevocationAction::None, action);
                }
                self.sanitized_preview = Some(sanitized);
                self.conflict_retry_count = 0;
                self.load_state = FileViewerLoadState::Ready;
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(err) if err.is_version_conflict() => {
                let action = self.handle_version_conflict();
                (RevocationAction::None, action)
            }
            Err(err) => {
                self.source_raw_in_flight = false;
                if self.text_content.is_some() {
                    self.sanitized_preview = None;
                    self.load_state = FileViewerLoadState::Ready;
                    self.error_message = Some(err.to_string());
                } else {
                    self.load_state = FileViewerLoadState::Failed(err.to_string());
                    self.error_message = Some(err.to_string());
                }
                (RevocationAction::None, VersionConflictAction::None)
            }
        }
    }

    pub fn apply_gallery_result(
        &mut self,
        generation: u64,
        result: Result<GalleryResponse, FileViewerClientError>,
    ) -> (RevocationAction, VersionConflictAction) {
        if let Err(ref err) = result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, VersionConflictAction::None);
        }
        if generation != self.gallery_generation {
            return (RevocationAction::None, VersionConflictAction::None);
        }
        match result {
            Ok(gallery) => {
                self.gallery_conflict_retry_count = 0;
                self.gallery = Some(gallery);
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(err) if err.is_version_conflict() => {
                if self.gallery_conflict_retry_count < MAX_CONFLICT_AUTO_RETRIES
                    && let (Some(pid), Some(path)) = (self.project_id.clone(), self.path.clone())
                {
                    self.gallery_conflict_retry_count =
                        self.gallery_conflict_retry_count.saturating_add(1);
                    return (
                        RevocationAction::None,
                        VersionConflictAction::RefetchMeta {
                            project_id: pid,
                            path,
                        },
                    );
                }
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(_) => (RevocationAction::None, VersionConflictAction::None),
        }
    }

    fn handle_version_conflict(&mut self) -> VersionConflictAction {
        self.active_etag = None;
        self.raw_bytes = None;
        self.raw_bytes_is_complete = false;
        self.text_content = None;
        self.sanitized_preview = None;
        self.decoded_image = None;
        self.source_raw_in_flight = false;
        self.pending_action = None;
        self.temp_files.cleanup_all();
        self.load_state = FileViewerLoadState::Conflict;
        if self.conflict_retry_count < MAX_CONFLICT_AUTO_RETRIES
            && let (Some(project_id), Some(path)) = (self.project_id.clone(), self.path.clone())
        {
            self.conflict_retry_count = self.conflict_retry_count.saturating_add(1);
            self.error_message = Some("파일이 바뀌었어요. 다시 불러오는 중이에요.".to_string());
            VersionConflictAction::RefetchMeta { project_id, path }
        } else {
            self.error_message = Some("파일이 바뀌었어요. 다시 불러와 주세요.".to_string());
            VersionConflictAction::None
        }
    }

    pub fn wipe_on_revocation(&mut self) {
        self.request_generation = self.request_generation.saturating_add(1);
        self.gallery_generation = self.gallery_generation.wrapping_add(1);
        self.source_raw_in_flight = false;
        self.conflict_retry_count = 0;
        self.gallery_conflict_retry_count = 0;
        self.temp_files.cleanup_all();
        self.executable_approvals.clear();
        self.project_id = None;
        self.path = None;
        self.meta = None;
        self.active_etag = None;
        self.raw_bytes = None;
        self.raw_bytes_is_complete = false;
        self.text_content = None;
        self.sanitized_preview = None;
        self.decoded_image = None;
        self.gallery = None;
        self.pending_action = None;
        self.status_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.load_state = FileViewerLoadState::Revoked;
        self.error_message = Some("이 파일을 볼 권한이 없어요".to_string());
    }

    pub fn close(&mut self) {
        self.request_generation = self.request_generation.saturating_add(1);
        self.gallery_generation = self.gallery_generation.wrapping_add(1);
        self.source_raw_in_flight = false;
        self.conflict_retry_count = 0;
        self.gallery_conflict_retry_count = 0;
        self.temp_files.cleanup_all();
        self.project_id = None;
        self.path = None;
        self.meta = None;
        self.active_etag = None;
        self.raw_bytes = None;
        self.raw_bytes_is_complete = false;
        self.text_content = None;
        self.sanitized_preview = None;
        self.decoded_image = None;
        self.gallery = None;
        self.pending_action = None;
        self.status_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.error_message = None;
        self.load_state = FileViewerLoadState::Idle;
    }

    pub fn stage_quicklook_temp_copy(&self) -> Result<PathBuf, TempFileError> {
        let meta = self.meta.as_ref().ok_or(TempFileError::BlockedKind)?;
        if !can_quicklook_preview(meta, self.allow_export) {
            return Err(TempFileError::BlockedKind);
        }
        if !self.raw_bytes_is_complete {
            return Err(TempFileError::BlockedKind);
        }
        let bytes = self
            .raw_bytes
            .as_deref()
            .ok_or(TempFileError::BlockedKind)?;
        let epoch = self.temp_files.current_epoch();
        self.temp_files.write_preview_copy(
            meta.viewer_kind,
            is_executable_file(meta),
            &meta.mime_type,
            &meta.name,
            bytes,
            epoch,
        )
    }

    pub fn copyable_text(&self) -> Option<String> {
        let meta = self.meta.as_ref()?;
        if !can_export_file(meta, self.allow_export) {
            return None;
        }
        match self.active_tab {
            FileViewerTab::Source => self
                .text_content
                .clone()
                .or_else(|| self.sanitized_preview.clone()),
            FileViewerTab::Hex => self
                .raw_bytes
                .as_deref()
                .filter(|b| !b.is_empty())
                .map(|b| format_hex_dump(b, MAX_HEX_PREVIEW_BYTES)),
            _ => self
                .sanitized_preview
                .clone()
                .or_else(|| self.text_content.clone()),
        }
        .or_else(|| Some(meta.path.clone()))
    }

    pub fn gallery_items(&self) -> &[GalleryItem] {
        self.gallery
            .as_ref()
            .map(|g| g.items.as_slice())
            .unwrap_or(&[])
    }
}

pub struct FileViewerCallbacks {
    pub on_select_tab: Arc<dyn Fn(FileViewerTab) + Send + Sync>,
    pub on_approve_executable: Arc<dyn Fn(String, String, String) + Send + Sync>,
    pub on_open_lightbox: Arc<dyn Fn() + Send + Sync>,
    pub on_copy: Arc<dyn Fn() + Send + Sync>,
    pub on_export: Arc<dyn Fn() + Send + Sync>,
    pub on_quicklook: Arc<dyn Fn() + Send + Sync>,
    pub on_page_table: Arc<dyn Fn(usize) + Send + Sync>,
    pub on_page_code: Arc<dyn Fn(usize) + Send + Sync>,
    pub on_retry: Arc<dyn Fn() + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

impl Default for FileViewerCallbacks {
    fn default() -> Self {
        Self {
            on_select_tab: Arc::new(|_| {}),
            on_approve_executable: Arc::new(|_, _, _| {}),
            on_open_lightbox: Arc::new(|| {}),
            on_copy: Arc::new(|| {}),
            on_export: Arc::new(|| {}),
            on_quicklook: Arc::new(|| {}),
            on_page_table: Arc::new(|_| {}),
            on_page_code: Arc::new(|_| {}),
            on_retry: Arc::new(|| {}),
            on_close: Arc::new(|| {}),
        }
    }
}

pub fn render_file_viewer(
    state: &FileViewerState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    callbacks: FileViewerCallbacks,
    fallback_body: Option<AnyElement>,
    render_markdown_preview: impl FnOnce(&str, &'static ThemePalette, &ScrollHandle) -> AnyElement,
) -> Div {
    let mut root = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.bg));

    let meta = state.meta.as_ref();
    let is_exec = meta.is_some_and(is_executable_file);
    let can_export = meta.is_some_and(|m| can_export_file(m, state.allow_export));
    let can_quicklook = cfg!(target_os = "macos")
        && meta.is_some_and(|m| can_quicklook_preview(m, state.allow_export));

    if let Some(m) = meta {
        root = root.child(render_toolbar(
            m,
            state,
            palette,
            lang,
            is_exec,
            can_export,
            can_quicklook,
            &callbacks,
        ));
    }

    if let Some(status) = state.status_message.as_deref() {
        root = root.child(
            div()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S1U))
                .bg(rgb(palette.s1))
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .child(status.to_string()),
        );
    }

    if let Some(err) = state.error_message.as_deref()
        && !matches!(state.load_state, FileViewerLoadState::Failed(_))
    {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        root = root.child(
            div()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S1U))
                .bg(danger_bg)
                .border_b_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }

    let body: AnyElement = match &state.load_state {
        FileViewerLoadState::Revoked => render_notice_card(
            IconName::Lock,
            palette.failed,
            lang.text(
                "이 파일을 볼 권한이 없어요",
                "You do not have access to this file",
            ),
            lang.text(
                "권한이 회수되어 캐시와 임시 파일을 지웠어요.",
                "Access was revoked and cached data was cleared.",
            ),
            palette,
            None,
        )
        .into_any_element(),
        FileViewerLoadState::Conflict => {
            let on_retry = Arc::clone(&callbacks.on_retry);
            render_notice_card(
                IconName::Refresh,
                palette.needs,
                lang.text("파일이 바뀌었어요", "The file has changed"),
                lang.text(
                    "최신 버전을 다시 확인한 뒤 열어 주세요.",
                    "Refresh to load the latest version.",
                ),
                palette,
                Some((
                    lang.text("다시 불러오기", "Reload"),
                    Arc::new(move || on_retry()),
                )),
            )
            .into_any_element()
        }
        FileViewerLoadState::LoadingMeta | FileViewerLoadState::LoadingBody => div()
            .flex_1()
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(space::S6U))
            .text_size(px(type_scale::BODY))
            .text_color(rgb(palette.fg3))
            .child(lang.text("파일을 불러오는 중이에요...", "Loading file..."))
            .into_any_element(),
        FileViewerLoadState::AwaitingExecutableApproval => {
            let on_approve = Arc::clone(&callbacks.on_approve_executable);
            let on_close = Arc::clone(&callbacks.on_close);
            render_executable_warning_card(
                state.project_id.as_deref(),
                meta,
                palette,
                lang,
                on_approve,
                on_close,
            )
            .into_any_element()
        }
        FileViewerLoadState::Failed(msg) => {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            div()
                .m(px(space::S3U))
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(danger_bg)
                .border(px(border::HAIRLINE))
                .border_color(danger_border)
                .text_size(px(type_scale::BODY))
                .text_color(danger_fg)
                .child(msg.clone())
                .into_any_element()
        }
        FileViewerLoadState::Idle => fallback_body.unwrap_or_else(|| {
            div()
                .flex_1()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p(px(space::S6U))
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg3))
                .child(lang.text("파일을 선택해 주세요.", "Select a file to view."))
                .into_any_element()
        }),
        FileViewerLoadState::Ready => render_ready_body(
            state,
            palette,
            lang,
            scroll,
            &callbacks,
            fallback_body,
            render_markdown_preview,
        ),
    };

    root.child(body)
}

fn render_toolbar(
    meta: &FileMetaResponse,
    state: &FileViewerState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    is_exec: bool,
    can_export: bool,
    can_quicklook: bool,
    callbacks: &FileViewerCallbacks,
) -> Div {
    let mut tabs = render_sunk_toggle_group(palette);
    let show_table_tab = matches!(meta.viewer_kind, ViewerKind::Csv | ViewerKind::Json);
    let show_preview_tab = matches!(
        meta.viewer_kind,
        ViewerKind::Html | ViewerKind::Svg | ViewerKind::Markdown | ViewerKind::Image
    );
    if show_preview_tab {
        let on_sel = Arc::clone(&callbacks.on_select_tab);
        tabs = tabs.child(render_tab_chip(
            "fv-tab-preview",
            lang.text("미리보기", "Preview"),
            state.active_tab == FileViewerTab::Preview,
            palette,
            move || on_sel(FileViewerTab::Preview),
        ));
    }
    if show_table_tab {
        let on_sel = Arc::clone(&callbacks.on_select_tab);
        tabs = tabs.child(render_tab_chip(
            "fv-tab-table",
            lang.text("표", "Table"),
            state.active_tab == FileViewerTab::Table,
            palette,
            move || on_sel(FileViewerTab::Table),
        ));
    }
    if !matches!(
        meta.viewer_kind,
        ViewerKind::Image
            | ViewerKind::Binary
            | ViewerKind::Pdf
            | ViewerKind::Audio
            | ViewerKind::Video
    ) {
        let on_sel = Arc::clone(&callbacks.on_select_tab);
        tabs = tabs.child(render_tab_chip(
            "fv-tab-source",
            lang.text("소스", "Source"),
            state.active_tab == FileViewerTab::Source,
            palette,
            move || on_sel(FileViewerTab::Source),
        ));
    }
    if meta.viewer_kind == ViewerKind::Binary {
        let on_sel_hex = Arc::clone(&callbacks.on_select_tab);
        tabs = tabs.child(render_tab_chip(
            "fv-tab-hex",
            "Hex",
            state.active_tab == FileViewerTab::Hex,
            palette,
            move || on_sel_hex(FileViewerTab::Hex),
        ));
        let on_sel_info = Arc::clone(&callbacks.on_select_tab);
        tabs = tabs.child(render_tab_chip(
            "fv-tab-info",
            lang.text("정보", "Info"),
            state.active_tab == FileViewerTab::Preview,
            palette,
            move || on_sel_info(FileViewerTab::Preview),
        ));
    }

    let mut actions = div().flex().items_center().gap(px(space::S1_5U));

    if meta.viewer_kind == ViewerKind::Image && !is_exec {
        let on_open = Arc::clone(&callbacks.on_open_lightbox);
        actions = actions.child(render_action_button(
            "fv-open-lightbox",
            lang.text("크게 보기", "Expand"),
            palette,
            move || on_open(),
        ));
    }
    if can_export && state.copyable_text().is_some() {
        let on_copy = Arc::clone(&callbacks.on_copy);
        actions = actions.child(render_action_button(
            "fv-copy",
            lang.text("복사", "Copy"),
            palette,
            move || on_copy(),
        ));
    }
    if can_quicklook {
        let on_ql = Arc::clone(&callbacks.on_quicklook);
        actions = actions.child(render_action_button(
            "fv-quicklook",
            lang.text("시스템 미리보기", "Quick Look"),
            palette,
            move || on_ql(),
        ));
    }
    let has_exportable_payload = (state.raw_bytes_is_complete && state.raw_bytes.is_some())
        || (meta.viewer_kind != ViewerKind::Binary && state.text_content.is_some())
        || matches!(
            meta.viewer_kind,
            ViewerKind::Binary | ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video
        );
    if can_export && has_exportable_payload {
        let on_exp = Arc::clone(&callbacks.on_export);
        actions = actions.child(render_action_button(
            "fv-export",
            lang.text("내보내기", "Export"),
            palette,
            move || on_exp(),
        ));
    }

    div()
        .flex_shrink_0()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(tabs)
        .child(actions)
}

fn render_tab_chip(
    id: &'static str,
    label: &'static str,
    active: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::XS))
        .cursor_pointer()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(if active {
            rgb(palette.s2)
        } else {
            crate::theme::transparent()
        })
        .text_color(if active {
            rgb(palette.fg)
        } else {
            rgb(palette.fg3)
        })
        .on_mouse_down(MouseButton::Left, move |_, _, _| on_click())
        .child(label)
}

fn render_action_button(
    id: &'static str,
    label: &'static str,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .cursor_pointer()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .on_mouse_down(MouseButton::Left, move |_, _, _| on_click())
        .child(label)
}

fn render_executable_warning_card(
    project_id: Option<&str>,
    meta: Option<&FileMetaResponse>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    on_approve: Arc<dyn Fn(String, String, String) + Send + Sync>,
    on_close: Arc<dyn Fn() + Send + Sync>,
) -> Div {
    let name = meta.map(|m| m.name.clone()).unwrap_or_default();
    let approval_pid = project_id.unwrap_or_default().to_string();
    let approval_path = meta.map(|m| m.path.clone()).unwrap_or_default();
    let approval_etag = meta.map(|m| m.etag.clone()).unwrap_or_default();
    let oversized = meta.is_some_and(|m| m.size_bytes > MAX_EXECUTABLE_SOURCE_BYTES);
    let (_, warn_bg, warn_border) = danger_pill_colors(palette);
    let mut actions = div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(space::S2U))
        .child(render_action_button(
            "fv-exec-cancel",
            lang.text("취소", "Cancel"),
            palette,
            move || on_close(),
        ));
    if !oversized {
        actions = actions.child(render_action_button(
            "fv-exec-approve",
            lang.text("내용만 보기", "View source only"),
            palette,
            move || {
                on_approve(
                    approval_pid.clone(),
                    approval_path.clone(),
                    approval_etag.clone(),
                )
            },
        ));
    }
    div()
        .flex_1()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(space::S6U))
        .child(
            div()
                .w_full()
                .max_w(px(dim::legacy::D420))
                .p(px(space::S4U))
                .rounded(px(radius::LG))
                .bg(warn_bg)
                .border(px(border::HAIRLINE))
                .border_color(warn_border)
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(icon_svg(
                            IconName::Alert,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.failed)),
                        ))
                        .child(
                            div()
                                .text_size(px(type_scale::TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(lang.text("실행 가능한 파일이에요", "Executable file")),
                        ),
                )
                .child(
                    div()
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg2))
                        .child(if oversized {
                            lang.text(
                                "파일 크기가 1 MiB를 넘어 내용을 표시할 수 없어요. 내보내기와 외부 열기는 차단돼요.",
                                "File exceeds 1 MiB and cannot be viewed inline. Exporting and opening externally are blocked.",
                            )
                        } else {
                            lang.text(
                                "실행하면 이 기기의 파일이 바뀔 수 있어요. 내용은 자동 실행 없이 UTF-8 텍스트로만 확인합니다. 내보내기와 외부 열기는 차단돼요.",
                                "Running this file may modify files on your device. Viewing reads UTF-8 text only without executing or exporting.",
                            )
                        }),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(name),
                )
                .child(actions),
        )
}

fn render_notice_card(
    icon: IconName,
    tone_color: u32,
    title: &'static str,
    body: &'static str,
    palette: &'static ThemePalette,
    action: Option<(&'static str, Arc<dyn Fn() + Send + Sync>)>,
) -> Div {
    let mut card = div()
        .w_full()
        .max_w(px(dim::legacy::D400))
        .p(px(space::S4U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::S2U))
        .child(icon_svg(
            icon,
            component_size::ICON_LG,
            Hsla::from(rgb(tone_color)),
        ))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title),
        )
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg3))
                .text_center()
                .child(body),
        );
    if let Some((label, on_act)) = action {
        card = card.child(render_action_button(
            "fv-notice-action",
            label,
            palette,
            move || on_act(),
        ));
    }
    div()
        .flex_1()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(space::S6U))
        .child(card)
}

fn render_ready_body(
    state: &FileViewerState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    callbacks: &FileViewerCallbacks,
    fallback_body: Option<AnyElement>,
    render_markdown_preview: impl FnOnce(&str, &'static ThemePalette, &ScrollHandle) -> AnyElement,
) -> AnyElement {
    let Some(meta) = state.meta.as_ref() else {
        return div().into_any_element();
    };
    if !meta.previewable && !is_executable_file(meta) && meta.viewer_kind != ViewerKind::Binary {
        return render_metadata_card(meta, palette, lang, state, callbacks).into_any_element();
    }
    match meta.viewer_kind {
        ViewerKind::Image => {
            if let Some(decoded) = state.decoded_image.as_ref() {
                let on_open = Arc::clone(&callbacks.on_open_lightbox);
                div()
                    .id("fv-image-stage")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .p(px(space::S4U))
                    .bg(rgb(palette.sunk))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, _, _| on_open())
                    .child(
                        img(gpui::ImageSource::Render(decoded.clone()))
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Contain),
                    )
                    .into_any_element()
            } else {
                render_notice_card(
                    IconName::File,
                    palette.fg3,
                    lang.text("이미지를 불러오지 못했어요", "Image unavailable"),
                    lang.text("다시 시도해 주세요.", "Please try again."),
                    palette,
                    None,
                )
                .into_any_element()
            }
        }
        ViewerKind::Csv => {
            let text = state.text_content.as_deref().unwrap_or("");
            if state.active_tab == FileViewerTab::Source {
                render_code_lines(
                    text,
                    state.code_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_code,
                )
                .into_any_element()
            } else {
                let delimiter = if meta.mime_type == "text/tab-separated-values"
                    || meta.path.to_ascii_lowercase().ends_with(".tsv")
                {
                    '\t'
                } else {
                    ','
                };
                let table = parse_delimited_table(text, delimiter);
                render_table_view(
                    &table,
                    state.table_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_table,
                )
                .into_any_element()
            }
        }
        ViewerKind::Json => {
            let text = state.text_content.as_deref().unwrap_or("");
            if state.active_tab == FileViewerTab::Table
                && let Some(table) = parse_json_table(text)
            {
                return render_table_view(
                    &table,
                    state.table_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_table,
                )
                .into_any_element();
            }
            let formatted = format_json_pretty(text).unwrap_or_else(|_| text.to_string());
            render_code_lines(
                &formatted,
                state.code_page,
                palette,
                lang,
                scroll,
                &callbacks.on_page_code,
            )
            .into_any_element()
        }
        ViewerKind::Html | ViewerKind::Svg => {
            let banner_text = lang.text(
                "스크립트와 외부 자료는 불러오지 않았어요. 안전한 텍스트·정적 정보만 표시합니다.",
                "Scripts and external resources are blocked. Showing safe text and static metadata only.",
            );
            let content = if state.active_tab == FileViewerTab::Preview {
                state
                    .sanitized_preview
                    .as_deref()
                    .or(state.text_content.as_deref())
                    .unwrap_or("")
            } else {
                match state.text_content.as_deref() {
                    Some(src) => src,
                    None => {
                        return div()
                            .flex_1()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p(px(space::S6U))
                            .text_size(px(type_scale::BODY))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text("소스를 불러오는 중이에요...", "Loading source..."))
                            .into_any_element();
                    }
                }
            };
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(space::S3U))
                        .py(px(space::S2U))
                        .bg(palette.tint_bg(palette.needs))
                        .border_b_1()
                        .border_color(palette.tint_border(palette.needs))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(banner_text),
                )
                .child(render_code_lines(
                    content,
                    state.code_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_code,
                ))
                .into_any_element()
        }
        ViewerKind::Markdown => {
            let text = state.text_content.as_deref().unwrap_or("");
            if state.active_tab == FileViewerTab::Preview {
                render_markdown_preview(text, palette, scroll)
            } else {
                render_code_lines(
                    text,
                    state.code_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_code,
                )
                .into_any_element()
            }
        }
        ViewerKind::Binary => {
            let bytes = state.raw_bytes.as_deref().unwrap_or(&[]);
            if state.active_tab == FileViewerTab::Hex {
                if bytes.is_empty() {
                    render_notice_card(
                        IconName::File,
                        palette.fg3,
                        lang.text("빈 파일이에요", "Empty file"),
                        lang.text(
                            "표시할 바이너리 데이터가 없어요.",
                            "No binary bytes to preview.",
                        ),
                        palette,
                        None,
                    )
                    .into_any_element()
                } else {
                    render_code_lines(
                        &format_hex_dump(bytes, MAX_HEX_PREVIEW_BYTES),
                        state.code_page,
                        palette,
                        lang,
                        scroll,
                        &callbacks.on_page_code,
                    )
                    .into_any_element()
                }
            } else {
                render_metadata_card(meta, palette, lang, state, callbacks).into_any_element()
            }
        }
        ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video => {
            render_metadata_card(meta, palette, lang, state, callbacks).into_any_element()
        }
        ViewerKind::Code | ViewerKind::Executable => {
            if meta.viewer_kind == ViewerKind::Code
                && !is_executable_file(meta)
                && meta.previewable
                && let Some(code_body) = fallback_body
            {
                return code_body;
            }
            let text = state.text_content.as_deref().unwrap_or("");
            render_code_lines(
                text,
                state.code_page,
                palette,
                lang,
                scroll,
                &callbacks.on_page_code,
            )
            .into_any_element()
        }
    }
}

fn render_metadata_card(
    meta: &FileMetaResponse,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    state: &FileViewerState,
    callbacks: &FileViewerCallbacks,
) -> Div {
    let ql = cfg!(target_os = "macos") && can_quicklook_preview(meta, state.allow_export);
    let can_exp = can_export_file(meta, state.allow_export)
        && ((state.raw_bytes_is_complete && state.raw_bytes.is_some())
            || (meta.viewer_kind != ViewerKind::Binary && state.text_content.is_some())
            || matches!(
                meta.viewer_kind,
                ViewerKind::Binary | ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video
            ));
    let action = if ql {
        let on_ql = Arc::clone(&callbacks.on_quicklook);
        Some((
            lang.text("시스템 미리보기로 열기", "Open in Quick Look"),
            Arc::new(move || on_ql()) as Arc<dyn Fn() + Send + Sync>,
        ))
    } else if can_exp {
        let on_exp = Arc::clone(&callbacks.on_export);
        Some((
            lang.text("파일 내보내기", "Export file"),
            Arc::new(move || on_exp()) as Arc<dyn Fn() + Send + Sync>,
        ))
    } else {
        None
    };

    let summary = format!("{} · {} bytes", meta.mime_type, meta.size_bytes);
    let title = if !meta.previewable && meta.viewer_kind != ViewerKind::Binary {
        lang.text("미리보기할 수 없는 파일", "Preview unavailable")
    } else {
        match meta.viewer_kind {
            ViewerKind::Pdf => lang.text("PDF 문서", "PDF document"),
            ViewerKind::Audio => lang.text("오디오 파일", "Audio file"),
            ViewerKind::Video => lang.text("동영상 파일", "Video file"),
            _ => lang.text("바이너리 파일", "Binary file"),
        }
    };
    let mut card = div()
        .w_full()
        .max_w(px(dim::legacy::D400))
        .p(px(space::S4U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::S2U))
        .child(icon_svg(
            IconName::File,
            component_size::ICON_LG,
            Hsla::from(rgb(palette.fg2)),
        ))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title),
        )
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .text_color(rgb(palette.fg2))
                .child(meta.name.clone()),
        )
        .child(
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(summary),
        );
    if let Some((label, on_act)) = action {
        card = card.child(render_action_button(
            "fv-meta-action",
            label,
            palette,
            move || on_act(),
        ));
    }
    div()
        .flex_1()
        .w_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(space::S6U))
        .child(card)
}

fn render_pagination_bar(
    id_prefix: &'static str,
    page: usize,
    total_pages: usize,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    on_page: &Arc<dyn Fn(usize) + Send + Sync>,
) -> Div {
    let mut bar = div()
        .flex_shrink_0()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(space::S2U));
    if page > 0 {
        let cb = Arc::clone(on_page);
        let prev = page - 1;
        bar = bar.child(render_action_button(
            if id_prefix == "tbl" {
                "fv-tbl-prev"
            } else {
                "fv-code-prev"
            },
            lang.text("이전", "Prev"),
            palette,
            move || cb(prev),
        ));
    }
    bar = bar.child(
        div()
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS2))
            .text_color(rgb(palette.fg3))
            .child(format!("{} / {}", page + 1, total_pages)),
    );
    if page + 1 < total_pages {
        let cb = Arc::clone(on_page);
        let next = page + 1;
        bar = bar.child(render_action_button(
            if id_prefix == "tbl" {
                "fv-tbl-next"
            } else {
                "fv-code-next"
            },
            lang.text("다음", "Next"),
            palette,
            move || cb(next),
        ));
    }
    bar
}

fn render_code_lines(
    text: &str,
    page: usize,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    on_page: &Arc<dyn Fn(usize) + Send + Sync>,
) -> Div {
    let lines = split_code_lines(text);
    let total_pages = lines.len().div_ceil(VISIBLE_CODE_LINES_PER_PAGE).max(1);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * VISIBLE_CODE_LINES_PER_PAGE;
    let end = (start + VISIBLE_CODE_LINES_PER_PAGE).min(lines.len());
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .p(px(space::S3U))
        .gap(px(space::S0_5U));
    for (offset, line) in lines[start..end].iter().enumerate() {
        let line_no = start + offset + 1;
        col = col.child(
            div()
                .w_full()
                .flex()
                .items_start()
                .gap(px(space::S3U))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(space::S8U))
                        .text_color(rgb(palette.fg4))
                        .child(format!("{line_no}")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(palette.fg))
                        .child(SharedString::from(line.clone())),
                ),
        );
    }
    let mut wrap = div().flex_1().min_h_0().w_full().flex().flex_col().child(
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_block_scroll_viewport("fv-code-scroll", scroll, col)),
    );
    if total_pages > 1 {
        wrap = wrap.child(render_pagination_bar(
            "code",
            clamped_page,
            total_pages,
            palette,
            lang,
            on_page,
        ));
    }
    wrap
}

fn render_table_view(
    table: &ParsedTable,
    page: usize,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    on_page: &Arc<dyn Fn(usize) + Send + Sync>,
) -> Div {
    let total_pages = table
        .rows
        .len()
        .div_ceil(VISIBLE_TABLE_ROWS_PER_PAGE)
        .max(1);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * VISIBLE_TABLE_ROWS_PER_PAGE;
    let end = (start + VISIBLE_TABLE_ROWS_PER_PAGE).min(table.rows.len());
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .p(px(space::S3U))
        .gap(px(space::S1U));
    if table.truncated {
        col = col.child(
            div()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(palette.tint_bg(palette.needs))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.needs))
                .child(lang.text(
                    "표가 커서 일부 행과 열만 표시해요.",
                    "Table exceeded limits; showing partial rows and columns.",
                )),
        );
    }
    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .bg(rgb(palette.s2))
        .rounded(px(radius::SM));
    for col_name in &table.columns {
        header = header.child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D80))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .truncate()
                .child(SharedString::from(col_name.clone())),
        );
    }
    col = col.child(header);
    for row in &table.rows[start..end] {
        let mut line = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .px(px(space::S2U))
            .py(px(space::S1U))
            .border_b_1()
            .border_color(rgba(palette.line));
        for cell in row {
            line = line.child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D80))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .truncate()
                    .child(SharedString::from(cell.clone())),
            );
        }
        col = col.child(line);
    }
    let mut wrap = div().flex_1().min_h_0().w_full().flex().flex_col().child(
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_block_scroll_viewport("fv-table-scroll", scroll, col)),
    );
    if total_pages > 1 {
        wrap = wrap.child(render_pagination_bar(
            "tbl",
            clamped_page,
            total_pages,
            palette,
            lang,
            on_page,
        ));
    }
    wrap
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta(kind: ViewerKind, is_executable: bool, etag: &str) -> FileMetaResponse {
        FileMetaResponse {
            exists: true,
            path: "scripts/run.sh".to_string(),
            name: "run.sh".to_string(),
            size_bytes: 128,
            etag: etag.to_string(),
            viewer_kind: kind,
            mime_type: "text/plain".to_string(),
            is_executable,
            previewable: !is_executable && kind != ViewerKind::Binary,
            max_preview_bytes: kind.max_preview_bytes(),
        }
    }

    #[test]
    fn f7_executable_gate_blocks_both_flags_export_and_invalidates_on_etag_change() {
        let mut state = FileViewerState::new(true);
        let etag_v1 = "\"aaaaaaaaaaaaaaaa\"";
        let etag_v2 = "\"bbbbbbbbbbbbbbbb\"";

        let exec_by_kind_only = sample_meta(ViewerKind::Executable, false, etag_v1);
        assert!(is_executable_file(&exec_by_kind_only));
        assert!(!can_export_file(&exec_by_kind_only, true));
        assert!(!can_quicklook_preview(&exec_by_kind_only, true));
        assert!(!state.can_fetch_raw(&exec_by_kind_only));

        let g1 = state.begin_open("p1".to_string(), "scripts/run.sh".to_string());
        let _ = state.apply_meta_result(g1, Ok(exec_by_kind_only.clone()));
        assert_eq!(
            state.load_state,
            FileViewerLoadState::AwaitingExecutableApproval
        );
        assert!(!state.can_read_executable_source("p1", &exec_by_kind_only));

        assert!(state.approve_current_executable("p1", "scripts/run.sh", etag_v1));
        assert!(state.can_read_executable_source("p1", &exec_by_kind_only));

        let exec_v2 = sample_meta(ViewerKind::Executable, false, etag_v2);
        assert!(!state.can_read_executable_source("p1", &exec_v2));

        let _ =
            state.apply_raw_result(g1, etag_v1, Ok((etag_v1.to_string(), b"bad\0bin".to_vec())));
        assert!(matches!(state.load_state, FileViewerLoadState::Failed(_)));

        let g2 = state.begin_open("p2".to_string(), "scripts/run.sh".to_string());
        let _ = state.apply_meta_result(g2, Ok(exec_by_kind_only.clone()));
        assert!(!state.approve_current_executable("p1", "scripts/run.sh", etag_v1));
        assert!(!state.approve_current_executable("p2", "scripts/other.sh", etag_v1));
        assert!(!state.approve_current_executable("p2", "scripts/run.sh", etag_v2));
        assert!(!state.can_read_executable_source("p2", &exec_by_kind_only));

        let mut oversized_exec = sample_meta(ViewerKind::Executable, true, etag_v2);
        oversized_exec.size_bytes = MAX_EXECUTABLE_SOURCE_BYTES + 1;
        let g3 = state.begin_open("p3".to_string(), "scripts/run.sh".to_string());
        let _ = state.apply_meta_result(g3, Ok(oversized_exec));
        assert!(!state.approve_current_executable("p3", "scripts/run.sh", etag_v2));
        assert!(matches!(state.load_state, FileViewerLoadState::Failed(_)));

        let exec_by_flag = sample_meta(ViewerKind::Code, true, etag_v1);
        assert!(is_executable_file(&exec_by_flag));
        assert!(!can_export_file(&exec_by_flag, true));
    }

    #[test]
    fn f6_revocation_on_stale_generation_wipes_state_gallery_and_temp_files() {
        let mut state = FileViewerState::new(true);
        let etag = "\"cccccccccccccccc\"";
        let g1 = state.begin_open("p1".to_string(), "docs/a.md".to_string());
        let _ = state.apply_meta_result(g1, Ok(sample_meta(ViewerKind::Markdown, false, etag)));
        let _ = state.apply_raw_result(g1, etag, Ok((etag.to_string(), b"# hello".to_vec())));
        let epoch = state.temp_files.current_epoch();
        let temp_path = state
            .temp_files
            .write_preview_copy(
                ViewerKind::Pdf,
                false,
                "application/pdf",
                "evil.html",
                b"%PDF",
                epoch,
            )
            .expect("write temp");
        assert!(temp_path.exists());
        assert_eq!(temp_path.extension().and_then(|e| e.to_str()), Some("pdf"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let root = state.temp_files.root_dir_path().expect("temp root");
            let mode = fs::metadata(&root).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        let stale_gen = g1.saturating_sub(1);
        let (rev, _) = state.apply_raw_result(
            stale_gen,
            etag,
            Err(FileViewerClientError::AuthRevoked {
                status: 403,
                message: "forbidden".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::WipeAll);
        assert_eq!(state.load_state, FileViewerLoadState::Revoked);
        assert!(state.text_content.is_none());
        assert!(state.raw_bytes.is_none());
        assert!(state.meta.is_none());
        assert!(state.gallery.is_none());
        assert!(!temp_path.exists());
    }

    #[test]
    fn f6_conflict_409_412_drops_etag_and_bounds_auto_retries() {
        let mut state = FileViewerState::new(true);
        let etag = "\"dddddddddddddddd\"";
        let g1 = state.begin_open("p1".to_string(), "docs/a.md".to_string());
        let _ = state.apply_meta_result(g1, Ok(sample_meta(ViewerKind::Markdown, false, etag)));
        let (_, conflict1) = state.apply_raw_result(
            g1,
            etag,
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "mismatch".to_string(),
            }),
        );
        assert_eq!(
            conflict1,
            VersionConflictAction::RefetchMeta {
                project_id: "p1".to_string(),
                path: "docs/a.md".to_string(),
            }
        );
        assert!(state.active_etag.is_none());
        assert_eq!(state.load_state, FileViewerLoadState::Conflict);
        assert_eq!(state.conflict_retry_count, 1);

        let g2 = state.begin_conflict_refetch("p1".to_string(), "docs/a.md".to_string());
        assert_eq!(state.conflict_retry_count, 1);
        let _ = state.apply_meta_result(g2, Ok(sample_meta(ViewerKind::Markdown, false, etag)));
        let (_, conflict2) = state.apply_raw_result(
            g2,
            etag,
            Err(FileViewerClientError::VersionConflict {
                status: 409,
                message: "still stale".to_string(),
            }),
        );
        assert_eq!(conflict2, VersionConflictAction::None);
        assert_eq!(state.load_state, FileViewerLoadState::Conflict);

        let g3 = state.begin_open("p1".to_string(), "docs/a.md".to_string());
        assert_eq!(state.conflict_retry_count, 0);
        let _ = state.apply_meta_result(g3, Ok(sample_meta(ViewerKind::Markdown, false, etag)));
        let (_, conflict3) = state.apply_raw_result(
            g3,
            etag,
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "reset".to_string(),
            }),
        );
        assert!(matches!(
            conflict3,
            VersionConflictAction::RefetchMeta { .. }
        ));
    }

    #[test]
    fn binary_and_media_meta_avoid_unbounded_eager_raw_fetch_and_pick_default_tab() {
        let mut state = FileViewerState::new(true);
        let etag = "\"eeeeeeeeeeeeeeee\"";
        let g1 = state.begin_open("p1".to_string(), "data.bin".to_string());
        let mut empty_bin = sample_meta(ViewerKind::Binary, false, etag);
        empty_bin.size_bytes = 0;
        let _ = state.apply_meta_result(g1, Ok(empty_bin));
        assert_eq!(state.active_tab, FileViewerTab::Hex);
        assert_eq!(state.load_state, FileViewerLoadState::Ready);

        let g2 = state.begin_open("p1".to_string(), "data2.bin".to_string());
        let mut non_empty_bin = sample_meta(ViewerKind::Binary, false, etag);
        non_empty_bin.size_bytes = 4096;
        let _ = state.apply_meta_result(g2, Ok(non_empty_bin));
        assert_eq!(state.active_tab, FileViewerTab::Hex);
        assert_eq!(state.load_state, FileViewerLoadState::LoadingBody);

        let g3 = state.begin_open("p1".to_string(), "movie.mp4".to_string());
        let mut video = sample_meta(ViewerKind::Video, false, etag);
        video.size_bytes = 50_000_000;
        video.previewable = true;
        let _ = state.apply_meta_result(g3, Ok(video));
        assert_eq!(state.load_state, FileViewerLoadState::Ready);

        assert_eq!(default_tab_for_kind(ViewerKind::Csv), FileViewerTab::Table);
        assert_eq!(
            default_tab_for_kind(ViewerKind::Code),
            FileViewerTab::Source
        );
        assert_eq!(
            default_tab_for_kind(ViewerKind::Markdown),
            FileViewerTab::Preview
        );
    }

    #[test]
    fn open_media_lightbox_rejects_stale_revoked_and_idle_states() {
        assert!(should_open_media_lightbox(
            5,
            5,
            &FileViewerLoadState::Ready
        ));
        assert!(!should_open_media_lightbox(
            6,
            5,
            &FileViewerLoadState::Ready
        ));
        assert!(!should_open_media_lightbox(
            5,
            5,
            &FileViewerLoadState::Revoked
        ));
        assert!(!should_open_media_lightbox(
            5,
            5,
            &FileViewerLoadState::Idle
        ));
    }

    #[test]
    fn temp_file_registry_blocks_html_svg_exec_and_guards_cleanup_epoch() {
        let reg = TempFileRegistry::new();
        let e0 = reg.current_epoch();
        assert_eq!(
            reg.write_preview_copy(
                ViewerKind::Html,
                false,
                "text/html",
                "a.html",
                b"<p>x</p>",
                e0
            ),
            Err(TempFileError::BlockedKind)
        );
        assert_eq!(
            reg.write_preview_copy(
                ViewerKind::Svg,
                false,
                "image/svg+xml",
                "a.svg",
                b"<svg/>",
                e0
            ),
            Err(TempFileError::BlockedKind)
        );
        assert_eq!(
            reg.write_preview_copy(
                ViewerKind::Code,
                true,
                "text/plain",
                "a.sh",
                b"#!/bin/sh",
                e0
            ),
            Err(TempFileError::BlockedKind)
        );
        reg.cleanup_all();
        assert_eq!(
            reg.write_preview_copy(
                ViewerKind::Pdf,
                false,
                "application/pdf",
                "a.pdf",
                b"%PDF",
                e0
            ),
            Err(TempFileError::Invalidated)
        );
    }

    #[test]
    fn csv_tsv_json_parsers_preserve_quotes_trailing_empty_extra_cols_and_caps() {
        let csv = "\u{feff}name,note,tail\r\n\"a,b\",\"line1\nline2\",\r\nx,y,z,extra\r\n";
        let table = parse_delimited_table(csv, ',');
        assert_eq!(table.column_count, 4);
        assert_eq!(table.columns, vec!["name", "note", "tail", "col_4"]);
        assert_eq!(table.rows[0], vec!["a,b", "line1\nline2", "", ""]);
        assert_eq!(table.rows[1], vec!["x", "y", "z", "extra"]);

        let tsv = "k\tv\na\t\n";
        let tsv_table = parse_delimited_table(tsv, '\t');
        assert_eq!(tsv_table.rows[0], vec!["a", ""]);

        let json = r#"[{"id":1,"name":"a"},{"id":2,"extra":true}]"#;
        let jt = parse_json_table(json).expect("json table");
        assert_eq!(jt.column_count, 3);
        assert_eq!(jt.rows[0], vec!["1", "a", ""]);
        assert_eq!(jt.rows[1], vec!["2", "", "true"]);

        let many_cols_header: String = (0..(MAX_TABLE_COLS + 10))
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let many_cols_row: String = (0..(MAX_TABLE_COLS + 10))
            .map(|i| format!("v{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let capped = parse_delimited_table(&format!("{many_cols_header}\n{many_cols_row}\n"), ',');
        assert!(capped.truncated);
        assert_eq!(capped.column_count, MAX_TABLE_COLS);
        assert!(!capped.rows.is_empty());
        assert_eq!(capped.rows[0].len(), MAX_TABLE_COLS);

        let mut exact_rows = String::from("a,b\n");
        for i in 0..MAX_TABLE_ROWS {
            exact_rows.push_str(&format!("{i},v\n"));
        }
        let exact = parse_delimited_table(&exact_rows, ',');
        assert!(!exact.truncated);
        assert_eq!(exact.rows.len(), MAX_TABLE_ROWS);

        let mut over_rows = exact_rows;
        over_rows.push_str("overflow,v\n");
        let over = parse_delimited_table(&over_rows, ',');
        assert!(over.truncated);
        assert_eq!(over.rows.len(), MAX_TABLE_ROWS);

        let wide_header: String = (0..MAX_TABLE_COLS)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut padded_csv = format!("{wide_header}\n");
        for _ in 0..600 {
            padded_csv.push_str("x\n");
        }
        let padded = parse_delimited_table(&padded_csv, ',');
        assert!(padded.truncated);
        assert_eq!(padded.column_count, MAX_TABLE_COLS);
        assert!(padded.rows.len() * padded.column_count <= MAX_TABLE_CELLS);
    }

    #[test]
    fn safe_external_url_blocks_non_https_credentials_and_loopback() {
        assert!(is_safe_external_url("https://example.com/docs"));
        for bad in [
            "http://example.com",
            "javascript:alert(1)",
            "data:text/html,hi",
            "file:///etc/passwd",
            "https://127.0.0.1:4000/api",
            "https://localhost/x",
            "https://user:pass@example.com/",
        ] {
            assert!(!is_safe_external_url(bad), "{bad}");
        }
    }

    #[test]
    fn can_complete_export_aborts_on_revoked_closed_stale_or_changed_target() {
        let etag_v1 = "\"1111111111111111\"";
        let etag_v2 = "\"2222222222222222\"";
        let ctx = ExportRequestContext {
            from_lightbox: false,
            expected_generation: 7,
            expected_project_id: "p1".to_string(),
            expected_path: "docs/report.pdf".to_string(),
            expected_etag: etag_v1.to_string(),
        };
        let valid = ExportTargetState {
            is_open: true,
            is_revoked: false,
            current_generation: 7,
            current_project_id: Some("p1"),
            current_path: Some("docs/report.pdf"),
            current_etag: Some(etag_v1),
            allow_export: true,
            is_executable: false,
        };
        assert!(can_complete_export(&ctx, &valid));

        let mut revoked = valid;
        revoked.is_revoked = true;
        assert!(!can_complete_export(&ctx, &revoked));

        let mut closed = valid;
        closed.is_open = false;
        assert!(!can_complete_export(&ctx, &closed));

        let mut next_gen = valid;
        next_gen.current_generation = 8;
        assert!(!can_complete_export(&ctx, &next_gen));

        let mut wrong_project = valid;
        wrong_project.current_project_id = Some("p2");
        assert!(!can_complete_export(&ctx, &wrong_project));

        let mut wrong_path = valid;
        wrong_path.current_path = Some("docs/other.pdf");
        assert!(!can_complete_export(&ctx, &wrong_path));

        let mut changed_etag = valid;
        changed_etag.current_etag = Some(etag_v2);
        assert!(!can_complete_export(&ctx, &changed_etag));

        let mut export_disabled = valid;
        export_disabled.allow_export = false;
        assert!(!can_complete_export(&ctx, &export_disabled));

        let mut executable = valid;
        executable.is_executable = true;
        assert!(!can_complete_export(&ctx, &executable));
    }

    #[test]
    fn html_and_svg_executable_gate_blocks_source_tab_raw_fetch_without_approval() {
        for kind in [ViewerKind::Html, ViewerKind::Svg] {
            let mut state = FileViewerState::new(true);
            let etag = "\"3333333333333333\"";
            let mut meta = sample_meta(kind, true, etag);
            meta.previewable = true;
            meta.path = "web/index.html".to_string();
            let g = state.begin_open("p1".to_string(), meta.path.clone());
            let _ = state.apply_meta_result(g, Ok(meta.clone()));
            assert_eq!(
                state.load_state,
                FileViewerLoadState::AwaitingExecutableApproval
            );
            assert!(
                state
                    .select_tab_source_request(FileViewerTab::Source)
                    .is_none()
            );
            assert_eq!(
                state.load_state,
                FileViewerLoadState::AwaitingExecutableApproval
            );

            state.load_state = FileViewerLoadState::Ready;
            assert!(
                state
                    .select_tab_source_request(FileViewerTab::Source)
                    .is_none()
            );
            assert_eq!(
                state.load_state,
                FileViewerLoadState::AwaitingExecutableApproval
            );

            assert!(state.approve_current_executable("p1", &meta.path, etag));
            state.active_tab = FileViewerTab::Source;
            assert!(state.take_source_tab_raw_request().is_none());
            let _ = state.apply_raw_result(
                g,
                etag,
                Err(FileViewerClientError::Transport {
                    message: "retry".to_string(),
                }),
            );
            state.load_state = FileViewerLoadState::Ready;
            let req = state
                .select_tab_source_request(FileViewerTab::Source)
                .expect("approved source fetch");
            assert_eq!(req.0, "p1");
            assert_eq!(req.1, meta.path);
            assert_eq!(req.2, etag);
            assert_eq!(req.3, MAX_EXECUTABLE_SOURCE_BYTES);
            assert_eq!(req.4, g);
            assert!(req.5);
        }
    }

    #[test]
    fn binary_preview_truncation_blocks_immediate_export_and_respects_export_cap() {
        let mut state = FileViewerState::new(true);
        let etag = "\"4444444444444444\"";
        let mut meta = sample_meta(ViewerKind::Binary, false, etag);
        meta.path = "dump.bin".to_string();
        meta.name = "dump.bin".to_string();
        meta.size_bytes = 4_096;
        let g = state.begin_open("p1".to_string(), meta.path.clone());
        let _ = state.apply_meta_result(g, Ok(meta.clone()));
        let preview = vec![0xab; MAX_HEX_PREVIEW_BYTES];
        let _ = state.apply_raw_result_with_range(g, etag, Ok((etag.to_string(), preview)), true);
        assert_eq!(state.load_state, FileViewerLoadState::Ready);
        assert!(!state.raw_bytes_is_complete);
        assert!(matches!(
            state.plan_export(),
            ExportPlan::FetchFull {
                max_bytes: 4_096,
                generation,
                ..
            } if generation == g
        ));

        let full = vec![0xcd; 4_096];
        let (_, _, action) = state.apply_raw_result_and_take_pending(
            g,
            etag,
            Ok((etag.to_string(), full.clone())),
            false,
        );
        assert_eq!(action, Some(PendingFileAction::Export));
        assert!(state.raw_bytes_is_complete);
        match state.plan_export() {
            ExportPlan::WriteNow { bytes, .. } => assert_eq!(bytes.len(), 4_096),
            other => panic!("expected WriteNow, got {other:?}"),
        }

        let mut small_meta = meta.clone();
        small_meta.size_bytes = 1_024;
        let g2 = state.begin_open("p1".to_string(), "small.bin".to_string());
        small_meta.path = "small.bin".to_string();
        let _ = state.apply_meta_result(g2, Ok(small_meta));
        let _ = state.apply_raw_result_with_range(
            g2,
            etag,
            Ok((etag.to_string(), vec![1u8; 1_024])),
            true,
        );
        assert!(state.raw_bytes_is_complete);
        assert!(matches!(state.plan_export(), ExportPlan::WriteNow { .. }));

        let mut huge_meta = meta;
        huge_meta.size_bytes = MAX_EXPORT_BYTES + 1;
        assert!(!can_export_file(&huge_meta, true));
        let g3 = state.begin_open("p1".to_string(), "huge.bin".to_string());
        huge_meta.path = "huge.bin".to_string();
        let _ = state.apply_meta_result(g3, Ok(huge_meta));
        state.load_state = FileViewerLoadState::Ready;
        assert_eq!(state.plan_export(), ExportPlan::Blocked);
    }

    #[test]
    fn stale_raw_response_does_not_consume_newer_pending_action() {
        let mut state = FileViewerState::new(true);
        let etag = "\"5555555555555555\"";
        let g1 = state.begin_open("p1".to_string(), "old.bin".to_string());
        let g2 = state.begin_open("p1".to_string(), "new.pdf".to_string());
        let mut pdf = sample_meta(ViewerKind::Pdf, false, etag);
        pdf.path = "new.pdf".to_string();
        pdf.previewable = true;
        let _ = state.apply_meta_result(g2, Ok(pdf));
        state.pending_action = Some(PendingFileAction::QuickLook);

        let (rev, conflict, action) = state.apply_raw_result_and_take_pending(
            g1,
            etag,
            Ok((etag.to_string(), vec![1, 2, 3])),
            false,
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(action, None);
        assert_eq!(state.pending_action, Some(PendingFileAction::QuickLook));
    }

    #[test]
    fn should_accept_open_request_rejects_stale_idle_and_revoked() {
        assert!(should_accept_open_request(
            3,
            3,
            &FileViewerLoadState::LoadingMeta
        ));
        assert!(!should_accept_open_request(
            4,
            3,
            &FileViewerLoadState::LoadingMeta
        ));
        assert!(!should_accept_open_request(
            3,
            3,
            &FileViewerLoadState::Idle
        ));
        assert!(!should_accept_open_request(
            3,
            3,
            &FileViewerLoadState::Revoked
        ));
    }

    #[test]
    fn non_previewable_media_blocks_quicklook_and_temp_copy() {
        let etag = "\"6666666666666666\"";
        for kind in [ViewerKind::Pdf, ViewerKind::Audio, ViewerKind::Video] {
            let mut meta = sample_meta(kind, false, etag);
            meta.previewable = false;
            assert!(!can_quicklook_preview(&meta, true));

            let mut state = FileViewerState::new(true);
            let g = state.begin_open("p1".to_string(), meta.path.clone());
            let _ = state.apply_meta_result(g, Ok(meta.clone()));
            state.raw_bytes = Some(b"data".to_vec());
            assert_eq!(
                state.stage_quicklook_temp_copy(),
                Err(TempFileError::BlockedKind)
            );

            meta.previewable = true;
            assert!(can_quicklook_preview(&meta, true));
        }
    }

    #[test]
    fn csv_quoted_newline_past_col_200_stays_in_single_row() {
        let header: String = (0..205)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let row: String = (0..205)
            .map(|i| {
                if i == 201 {
                    "\"line1\nline2\"".to_string()
                } else {
                    format!("v{i}")
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let parsed = parse_delimited_table(&format!("{header}\n{row}\n"), ',');
        assert!(parsed.truncated);
        assert_eq!(parsed.column_count, MAX_TABLE_COLS);
        assert_eq!(parsed.rows.len(), 1);
    }

    #[test]
    fn non_image_meta_clears_stale_gallery() {
        let mut state = FileViewerState::new(true);
        let etag = "\"7777777777777777\"";
        state.gallery = Some(GalleryResponse {
            dir: "imgs".to_string(),
            items: Vec::new(),
            truncated: false,
        });
        let g = state.begin_open("p1".to_string(), "notes.md".to_string());
        let _ = state.apply_meta_result(g, Ok(sample_meta(ViewerKind::Markdown, false, etag)));
        assert!(state.gallery.is_none());
    }

    #[test]
    fn stale_gallery_response_after_begin_open_is_ignored() {
        let mut state = FileViewerState::new(true);
        let etag = "\"8888888888888888\"";
        let g1 = state.begin_open("p1".to_string(), "imgs/a.png".to_string());
        let _ = state.apply_meta_result(g1, Ok(sample_meta(ViewerKind::Image, false, etag)));
        let gal_a = state.begin_gallery();

        let _ = state.begin_open("p1".to_string(), "notes/b.md".to_string());
        let stale_gallery = GalleryResponse {
            dir: "imgs".to_string(),
            items: Vec::new(),
            truncated: false,
        };
        let (rev, conflict) = state.apply_gallery_result(gal_a, Ok(stale_gallery.clone()));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert!(state.gallery.is_none());

        let (rev, conflict) = state.apply_gallery_result(
            gal_a,
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "conflict".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);

        let g2 = state.begin_open("p1".to_string(), "imgs/b.png".to_string());
        let _ = state.apply_meta_result(g2, Ok(sample_meta(ViewerKind::Image, false, etag)));
        let (rev, conflict) = state.apply_gallery_result(gal_a, Ok(stale_gallery));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert!(state.gallery.is_none());

        let gal_b = state.begin_gallery();
        assert_ne!(gal_a, gal_b);
        let fresh_gallery = GalleryResponse {
            dir: "imgs".to_string(),
            items: Vec::new(),
            truncated: false,
        };
        let (rev, conflict) = state.apply_gallery_result(gal_b, Ok(fresh_gallery));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert!(state.gallery.is_some());
    }

    #[test]
    fn html_source_tab_clicked_during_loading_body_fetches_raw_once_and_blocks_executable() {
        let mut state = FileViewerState::new(true);
        let etag = "\"9999999999999999\"";
        let mut html_meta = sample_meta(ViewerKind::Html, false, etag);
        html_meta.path = "web/page.html".to_string();
        html_meta.previewable = true;
        let g = state.begin_open("p1".to_string(), html_meta.path.clone());
        let _ = state.apply_meta_result(g, Ok(html_meta.clone()));
        assert_eq!(state.load_state, FileViewerLoadState::LoadingBody);

        let req = state
            .select_tab_source_request(FileViewerTab::Source)
            .expect("source tab raw fetch during LoadingBody");
        assert_eq!(req.0, "p1");
        assert_eq!(req.1, "web/page.html");
        assert_eq!(req.2, etag);
        assert_eq!(req.4, g);
        assert!(!req.5);
        assert!(
            state
                .select_tab_source_request(FileViewerTab::Source)
                .is_none()
        );

        let (rev, conflict) =
            state.apply_preview_result(g, etag, Ok((etag.to_string(), "safe preview".to_string())));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(state.load_state, FileViewerLoadState::Ready);
        assert!(state.take_source_tab_raw_request().is_none());

        let (rev, conflict) =
            state.apply_raw_result(g, etag, Ok((etag.to_string(), b"<h1>Hello</h1>".to_vec())));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(state.text_content.as_deref(), Some("<h1>Hello</h1>"));

        let mut exec_html = sample_meta(ViewerKind::Html, true, etag);
        exec_html.path = "web/exec.html".to_string();
        exec_html.previewable = true;
        let g_exec = state.begin_open("p1".to_string(), exec_html.path.clone());
        let _ = state.apply_meta_result(g_exec, Ok(exec_html));
        state.load_state = FileViewerLoadState::LoadingBody;
        assert!(
            state
                .select_tab_source_request(FileViewerTab::Source)
                .is_none()
        );
        assert_eq!(
            state.load_state,
            FileViewerLoadState::AwaitingExecutableApproval
        );

        let mut fallback_state = FileViewerState::new(true);
        let gf = fallback_state.begin_open("p1".to_string(), html_meta.path.clone());
        let _ = fallback_state.apply_meta_result(gf, Ok(html_meta));
        fallback_state.active_tab = FileViewerTab::Source;
        let _ = fallback_state.apply_preview_result(
            gf,
            etag,
            Ok((etag.to_string(), "preview".to_string())),
        );
        assert!(fallback_state.take_source_tab_raw_request().is_some());
        assert!(fallback_state.take_source_tab_raw_request().is_none());
    }

    #[test]
    fn incomplete_raw_for_pending_export_clears_status_and_sets_error() {
        let mut state = FileViewerState::new(true);
        let etag = "\"aaaaaaaaaaaaaaaa\"";
        let mut meta = sample_meta(ViewerKind::Binary, false, etag);
        meta.path = "archive.bin".to_string();
        meta.name = "archive.bin".to_string();
        meta.size_bytes = 4_096;
        let g = state.begin_open("p1".to_string(), meta.path.clone());
        let _ = state.apply_meta_result(g, Ok(meta));
        state.load_state = FileViewerLoadState::Ready;
        assert!(matches!(state.plan_export(), ExportPlan::FetchFull { .. }));
        assert!(state.status_message.is_some());

        let (rev, conflict, action) = state.apply_raw_result_and_take_pending(
            g,
            etag,
            Ok((etag.to_string(), vec![0xaa; 1_024])),
            false,
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(action, None);
        assert!(!state.raw_bytes_is_complete);
        assert!(state.pending_action.is_none());
        assert!(state.status_message.is_none());
        assert_eq!(
            state.error_message.as_deref(),
            Some("파일 전체를 불러오지 못해 내보내기를 완료할 수 없어요.")
        );

        state.error_message = None;
        state.status_message = Some("미리보기 파일을 불러오는 중이에요...".to_string());
        state.pending_action = Some(PendingFileAction::QuickLook);
        let (_, _, ql_action) = state.apply_raw_result_and_take_pending(
            g,
            etag,
            Ok((etag.to_string(), vec![0xbb; 1_024])),
            false,
        );
        assert_eq!(ql_action, None);
        assert!(state.status_message.is_none());
        assert_eq!(
            state.error_message.as_deref(),
            Some("파일 전체를 불러오지 못해 미리보기를 열 수 없어요.")
        );
    }

    #[test]
    fn late_preview_error_keeps_ready_when_html_raw_source_loaded() {
        let mut state = FileViewerState::new(true);
        let etag = "\"bbbbbbbbbbbbbbbb\"";
        let mut html_meta = sample_meta(ViewerKind::Html, false, etag);
        html_meta.path = "web/index.html".to_string();
        html_meta.previewable = true;
        let g = state.begin_open("p1".to_string(), html_meta.path.clone());
        let _ = state.apply_meta_result(g, Ok(html_meta));
        assert!(
            state
                .select_tab_source_request(FileViewerTab::Source)
                .is_some()
        );

        let (rev, conflict) =
            state.apply_raw_result(g, etag, Ok((etag.to_string(), b"<h1>Source</h1>".to_vec())));
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(state.load_state, FileViewerLoadState::Ready);
        assert_eq!(state.text_content.as_deref(), Some("<h1>Source</h1>"));

        let (rev, conflict) = state.apply_preview_result(
            g,
            etag,
            Err(FileViewerClientError::Transport {
                message: "preview timeout".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(state.load_state, FileViewerLoadState::Ready);
        assert_eq!(state.text_content.as_deref(), Some("<h1>Source</h1>"));
        assert!(state.sanitized_preview.is_none());
        assert!(state.error_message.is_some());
    }

    #[test]
    fn stage_quicklook_temp_copy_rejects_incomplete_raw_bytes() {
        let mut state = FileViewerState::new(true);
        let etag = "\"cccccccccccccccc\"";
        let mut pdf = sample_meta(ViewerKind::Pdf, false, etag);
        pdf.path = "docs/report.pdf".to_string();
        pdf.name = "report.pdf".to_string();
        pdf.mime_type = "application/pdf".to_string();
        pdf.previewable = true;
        pdf.size_bytes = 8;
        let g = state.begin_open("p1".to_string(), pdf.path.clone());
        let _ = state.apply_meta_result(g, Ok(pdf));
        state.raw_bytes = Some(b"%PDF".to_vec());
        state.raw_bytes_is_complete = false;
        assert_eq!(
            state.stage_quicklook_temp_copy(),
            Err(TempFileError::BlockedKind)
        );

        state.raw_bytes = Some(b"%PDF-1.7".to_vec());
        state.raw_bytes_is_complete = true;
        let staged = state
            .stage_quicklook_temp_copy()
            .expect("complete raw bytes should stage");
        assert!(staged.exists());
        state.close();
    }

    #[test]
    fn raw_transport_error_clears_pending_export_and_status_message() {
        let mut state = FileViewerState::new(true);
        let etag = "\"dddddddddddddddd\"";
        let mut meta = sample_meta(ViewerKind::Binary, false, etag);
        meta.path = "archive.bin".to_string();
        meta.name = "archive.bin".to_string();
        meta.size_bytes = 2_048;
        let g = state.begin_open("p1".to_string(), meta.path.clone());
        let _ = state.apply_meta_result(g, Ok(meta));
        state.load_state = FileViewerLoadState::Ready;
        assert!(matches!(state.plan_export(), ExportPlan::FetchFull { .. }));
        assert_eq!(state.pending_action, Some(PendingFileAction::Export));
        assert!(state.status_message.is_some());

        let (rev, conflict, action) = state.apply_raw_result_and_take_pending(
            g,
            etag,
            Err(FileViewerClientError::Transport {
                message: "network down".to_string(),
            }),
            false,
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert_eq!(action, None);
        assert!(state.pending_action.is_none());
        assert!(state.status_message.is_none());
        assert!(matches!(state.load_state, FileViewerLoadState::Failed(_)));
        assert!(state.error_message.is_some());
    }
}
