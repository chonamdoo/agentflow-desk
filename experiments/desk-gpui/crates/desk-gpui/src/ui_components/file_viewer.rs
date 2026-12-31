use std::borrow::Cow;
use std::collections::HashSet;
use std::collections::hash_map::DefaultHasher;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use desk_protocol::file_viewer::{
    FileMetaResponse, FileViewerClientError, GalleryItem, GalleryResponse,
    MAX_EXECUTABLE_SOURCE_BYTES, MAX_IMAGE_PREVIEW_BYTES, MAX_PDF_PREVIEW_BYTES,
    MAX_RAW_SERVE_BYTES, MAX_SVG_PREVIEW_BYTES, MAX_TEXT_PREVIEW_BYTES, ViewerKind,
    etags_match_strict, is_executable_meta, is_strong_etag, validate_executable_source_bytes,
};
use desk_protocol::{
    InlineGenUiBlock, ParsedInlineReportEntry, compile_inline_report_json,
    extract_inline_report_entries,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ObjectFit, ParentElement, Pixels, Point, Render,
    RenderImage, ScrollHandle, ShapedLine, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, UTF16Selection, Window, div, img, prelude::*, px, relative, rgb, rgba, size,
};
use serde_json::Value;

use crate::composer::{
    ComposerBuffer, SingleLineInputContent, SingleLineInputStyle, paint_single_line_input,
    request_single_line_input_layout, shape_single_line_input,
};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, border, component_size, danger_pill_colors, dim,
    is_primary_shortcut_modifier, radius, space, type_scale,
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
pub const MAX_NOTEBOOK_PREVIEW_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_NOTEBOOK_CELLS: usize = 200;
pub const MAX_NOTEBOOK_OUTPUTS_PER_CELL: usize = 20;
const NOTEBOOK_MAX_IMAGE_BASE64_CHARS: usize = 512_000;
const NOTEBOOK_MAX_IMAGES: usize = 16;
const ACTIVE_NOTEBOOK_MIMES: &[&str] = &[
    "text/html",
    "application/javascript",
    "text/javascript",
    "application/vnd.jupyter.widget-view+json",
];
const CHART_SCHEMAS: &[&str] = &["nara.report.v1", "afdesk.chart/1", "report.v1"];
pub const MAX_CHART_KPIS: usize = 12;
pub const MAX_CHART_GROUPS: usize = 8;
pub const MAX_CHART_BARS_PER_GROUP: usize = 50;
pub const MAX_SVG_RENDER_EDGE_PX: f32 = 1024.0;
pub const MAX_SVG_RENDER_PIXELS: u64 = 1024 * 1024;
pub const MAX_SVG_ASPECT_RATIO: f32 = 8.0;
pub const MAX_SVG_RENDER_NODES: usize = 2_000;
pub const MAX_SVG_RENDER_SCALE: f32 = 2.0;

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

struct CachedJsonPreview {
    etag: Option<String>,
    text_hash: u64,
    text_len: usize,
    notebook: Option<Arc<ParsedNotebook>>,
    chart: Option<Arc<ParsedChart>>,
    table: Option<Arc<ParsedTable>>,
    pretty: Option<Arc<String>>,
}

#[derive(Clone)]
struct CachedJsonViews {
    notebook: Option<Arc<ParsedNotebook>>,
    chart: Option<Arc<ParsedChart>>,
    table: Option<Arc<ParsedTable>>,
}

#[derive(Default)]
struct CachedJsonSlotInner {
    entry: Option<CachedJsonPreview>,
    retired_images: Vec<Arc<RenderImage>>,
}

#[derive(Default)]
struct CachedJsonSlot(Mutex<CachedJsonSlotInner>);

fn retire_cached_json_images(target: &mut Vec<Arc<RenderImage>>, prev: Option<CachedJsonPreview>) {
    if let Some(nb) = prev.and_then(|cached| cached.notebook) {
        target.extend(nb.rendered_images.iter().cloned());
    }
}

impl fmt::Debug for CachedJsonSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let populated = self.0.lock().ok().is_some_and(|g| g.entry.is_some());
        f.debug_struct("CachedJsonSlot")
            .field("populated", &populated)
            .finish()
    }
}

impl CachedJsonSlot {
    fn clear(&self) {
        if let Ok(mut guard) = self.0.lock() {
            let prev = guard.entry.take();
            retire_cached_json_images(&mut guard.retired_images, prev);
        }
    }

    fn set(&self, value: CachedJsonPreview) {
        if let Ok(mut guard) = self.0.lock() {
            let prev = guard.entry.replace(value);
            retire_cached_json_images(&mut guard.retired_images, prev);
        }
    }

    fn take_retired_images(&self) -> Vec<Arc<RenderImage>> {
        self.0
            .lock()
            .ok()
            .map(|mut guard| std::mem::take(&mut guard.retired_images))
            .unwrap_or_default()
    }
}

fn hash_text_bytes(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.as_bytes().hash(&mut hasher);
    hasher.finish()
}

fn parse_json_value_bounded(input: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(input).ok()?;
    if json_depth(&value, 0) > MAX_JSON_DEPTH {
        return None;
    }
    Some(value)
}

fn build_json_cache(etag: Option<String>, text: &str) -> CachedJsonPreview {
    let text_hash = hash_text_bytes(text);
    let text_len = text.len();
    let parsed_value = if text.len() as u64 <= MAX_NOTEBOOK_PREVIEW_BYTES && !text.contains('\0') {
        parse_json_value_bounded(text)
    } else {
        None
    };
    let notebook = parsed_value
        .as_ref()
        .and_then(|value| parse_notebook_preview_from_value(value).map(Arc::new));
    let chart = if notebook.is_none() {
        parsed_value
            .as_ref()
            .and_then(|value| parse_chart_preview_from_value(text, value).map(Arc::new))
    } else {
        None
    };
    let table = if notebook.is_none() && chart.is_none() {
        parsed_value
            .as_ref()
            .and_then(|value| parse_json_table_from_value(value).map(Arc::new))
    } else {
        None
    };
    CachedJsonPreview {
        etag,
        text_hash,
        text_len,
        notebook,
        chart,
        table,
        pretty: None,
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
    let value = parse_json_value_bounded(input)?;
    parse_json_table_from_value(&value)
}

fn parse_json_table_from_value(value: &Value) -> Option<ParsedTable> {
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

pub fn find_line_matches(text: &str, query: &str) -> Vec<usize> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let content = text.strip_prefix('\u{feff}').unwrap_or(text);
    content
        .split('\n')
        .enumerate()
        .filter_map(|(idx, line)| {
            let trimmed = line.strip_suffix('\r').unwrap_or(line);
            trimmed.to_lowercase().contains(&needle).then_some(idx + 1)
        })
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
    pub expanded: bool,
    pub table_page: usize,
    pub code_page: usize,
    pub find_query: String,
    pub find_match_idx: usize,
    pub find_epoch: u64,
    pub raw_bytes: Option<Vec<u8>>,
    pub raw_bytes_is_complete: bool,
    pub text_content: Option<String>,
    pub sanitized_preview: Option<String>,
    pub decoded_image: Option<Arc<RenderImage>>,
    pub svg_decode_attempted: bool,
    pub svg_block_reason: Option<String>,
    pub gallery: Option<GalleryResponse>,
    pub allow_export: bool,
    pub pending_action: Option<PendingFileAction>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    executable_approvals: HashSet<ExecutableApprovalKey>,
    source_raw_in_flight: bool,
    json_cache: CachedJsonSlot,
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
            expanded: false,
            table_page: 0,
            code_page: 0,
            find_query: String::new(),
            find_match_idx: 0,
            find_epoch: 0,
            raw_bytes: None,
            raw_bytes_is_complete: false,
            text_content: None,
            sanitized_preview: None,
            decoded_image: None,
            svg_decode_attempted: false,
            svg_block_reason: None,
            gallery: None,
            allow_export,
            pending_action: None,
            status_message: None,
            error_message: None,
            executable_approvals: HashSet::new(),
            source_raw_in_flight: false,
            json_cache: CachedJsonSlot::default(),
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
        self.svg_decode_attempted = false;
        self.svg_block_reason = None;
        self.json_cache.clear();
        self.pending_action = None;
        self.status_message = None;
        self.error_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.reset_find();
        self.load_state = FileViewerLoadState::LoadingMeta;
        self.active_tab = FileViewerTab::Preview;
        self.expanded = false;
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
                self.reset_find();
                self.status_message = None;
                self.meta = Some(meta.clone());
                self.error_message = None;
                self.raw_bytes = None;
                self.raw_bytes_is_complete = false;
                self.text_content = None;
                self.sanitized_preview = None;
                self.decoded_image = None;
                self.svg_decode_attempted = false;
                self.svg_block_reason = None;
                self.json_cache.clear();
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
                self.reset_find();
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
                            self.reset_find();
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
                            self.reset_find();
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
                    let is_notebook_file = is_notebook_meta(&meta);
                    let cap = if is_export_full {
                        MAX_EXPORT_BYTES
                    } else if meta.viewer_kind == ViewerKind::Svg {
                        MAX_SVG_PREVIEW_BYTES
                    } else if is_notebook_file {
                        MAX_NOTEBOOK_PREVIEW_BYTES
                    } else {
                        MAX_TEXT_PREVIEW_BYTES
                    };
                    if bytes.len() as u64 > cap {
                        let msg = "파일 크기가 미리보기 제한을 넘었어요".to_string();
                        self.pending_action = None;
                        self.status_message = None;
                        self.reset_find();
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
                        if meta.viewer_kind == ViewerKind::Svg {
                            self.decoded_image = None;
                            self.svg_decode_attempted = false;
                            self.svg_block_reason = None;
                        }
                        if meta.viewer_kind == ViewerKind::Json {
                            if self.initial_json_tab(&text) == FileViewerTab::Preview {
                                self.active_tab = FileViewerTab::Preview;
                            }
                        } else {
                            self.json_cache.clear();
                        }
                        self.text_content = Some(text);
                        self.reset_find();
                        if !matches!(meta.viewer_kind, ViewerKind::Html | ViewerKind::Svg) {
                            self.raw_bytes_is_complete = complete;
                            self.raw_bytes = Some(bytes);
                        }
                        self.conflict_retry_count = 0;
                        self.load_state = FileViewerLoadState::Ready;
                    } else {
                        let msg = "UTF-8 텍스트로 읽을 수 없는 파일이에요".to_string();
                        self.reset_find();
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
                self.reset_find();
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
                self.decoded_image = None;
                self.svg_decode_attempted = false;
                self.svg_block_reason = None;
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
                    self.reset_find();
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
        self.svg_decode_attempted = false;
        self.svg_block_reason = None;
        self.json_cache.clear();
        self.source_raw_in_flight = false;
        self.pending_action = None;
        self.temp_files.cleanup_all();
        self.expanded = false;
        self.reset_find();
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
        self.svg_decode_attempted = false;
        self.svg_block_reason = None;
        self.json_cache.clear();
        self.gallery = None;
        self.pending_action = None;
        self.status_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.reset_find();
        self.expanded = false;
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
        self.svg_decode_attempted = false;
        self.svg_block_reason = None;
        self.json_cache.clear();
        self.gallery = None;
        self.pending_action = None;
        self.status_message = None;
        self.table_page = 0;
        self.code_page = 0;
        self.reset_find();
        self.expanded = false;
        self.error_message = None;
        self.load_state = FileViewerLoadState::Idle;
    }

    pub fn reset_find(&mut self) {
        self.find_query.clear();
        self.find_match_idx = 0;
        self.find_epoch = self.find_epoch.wrapping_add(1);
    }

    pub fn clear_json_cache(&mut self) {
        self.json_cache.clear();
    }

    pub fn take_retired_viewer_images(&mut self) -> Vec<Arc<RenderImage>> {
        self.json_cache.take_retired_images()
    }

    pub(crate) fn initial_json_tab(&self, text: &str) -> FileViewerTab {
        let cached = self.json_preview_cached(text);
        if cached.notebook.is_some() || cached.chart.is_some() {
            FileViewerTab::Preview
        } else if cached.table.is_some() {
            FileViewerTab::Table
        } else {
            FileViewerTab::Source
        }
    }

    fn json_preview_cached(&self, text: &str) -> CachedJsonViews {
        let text_hash = hash_text_bytes(text);
        let text_len = text.len();
        if let Ok(guard) = self.json_cache.0.lock()
            && let Some(cached) = guard.entry.as_ref()
            && cached.etag == self.active_etag
            && cached.text_len == text_len
            && cached.text_hash == text_hash
        {
            return CachedJsonViews {
                notebook: cached.notebook.clone(),
                chart: cached.chart.clone(),
                table: cached.table.clone(),
            };
        }
        let built = build_json_cache(self.active_etag.clone(), text);
        let views = CachedJsonViews {
            notebook: built.notebook.clone(),
            chart: built.chart.clone(),
            table: built.table.clone(),
        };
        self.json_cache.set(built);
        views
    }

    fn json_pretty_cached(&self, text: &str) -> Arc<String> {
        let text_hash = hash_text_bytes(text);
        let text_len = text.len();
        if let Ok(guard) = self.json_cache.0.lock()
            && let Some(cached) = guard.entry.as_ref()
            && cached.etag == self.active_etag
            && cached.text_len == text_len
            && cached.text_hash == text_hash
            && let Some(pretty) = cached.pretty.as_ref()
        {
            return Arc::clone(pretty);
        }
        let formatted = Arc::new(format_json_pretty(text).unwrap_or_else(|_| text.to_string()));
        if let Ok(mut guard) = self.json_cache.0.lock()
            && let Some(cached) = guard.entry.as_mut()
            && cached.etag == self.active_etag
            && cached.text_len == text_len
            && cached.text_hash == text_hash
        {
            cached.pretty = Some(Arc::clone(&formatted));
        }
        formatted
    }

    pub fn searchable_source_text(&self) -> Option<Cow<'_, str>> {
        if self.load_state != FileViewerLoadState::Ready {
            return None;
        }
        let meta = self.meta.as_ref()?;
        if !meta.previewable && !is_executable_file(meta) && meta.viewer_kind != ViewerKind::Binary
        {
            return None;
        }
        match meta.viewer_kind {
            ViewerKind::Image
            | ViewerKind::Pdf
            | ViewerKind::Audio
            | ViewerKind::Video
            | ViewerKind::Binary => None,
            ViewerKind::Csv | ViewerKind::Markdown => {
                if self.active_tab == FileViewerTab::Source {
                    self.text_content.as_deref().map(Cow::Borrowed)
                } else {
                    None
                }
            }
            ViewerKind::Json => {
                let text = self.text_content.as_deref()?;
                let cached = self.json_preview_cached(text);
                if self.active_tab == FileViewerTab::Preview
                    && (cached.notebook.is_some() || cached.chart.is_some())
                {
                    return None;
                }
                if self.active_tab == FileViewerTab::Table && cached.table.is_some() {
                    return None;
                }
                Some(Cow::Owned((*self.json_pretty_cached(text)).clone()))
            }
            ViewerKind::Html | ViewerKind::Svg => {
                if self.active_tab == FileViewerTab::Preview {
                    if meta.viewer_kind == ViewerKind::Svg && self.decoded_image.is_some() {
                        return None;
                    }
                    self.sanitized_preview
                        .as_deref()
                        .or(self.text_content.as_deref())
                        .map(Cow::Borrowed)
                } else {
                    self.text_content.as_deref().map(Cow::Borrowed)
                }
            }
            ViewerKind::Code | ViewerKind::Executable => {
                self.text_content.as_deref().map(Cow::Borrowed)
            }
        }
    }

    pub fn active_find_matches(&self) -> Vec<usize> {
        let Some(text) = self.searchable_source_text() else {
            return Vec::new();
        };
        find_line_matches(text.as_ref(), &self.find_query)
    }

    pub fn sync_page_for_active_find_match(&mut self) -> Option<usize> {
        let matches = self.active_find_matches();
        if matches.is_empty() {
            self.find_match_idx = 0;
            return None;
        }
        let idx = self.find_match_idx % matches.len();
        self.find_match_idx = idx;
        let zero_based = matches[idx].saturating_sub(1);
        self.code_page = zero_based / VISIBLE_CODE_LINES_PER_PAGE;
        Some(zero_based % VISIBLE_CODE_LINES_PER_PAGE)
    }

    pub fn apply_find_query(&mut self, epoch: u64, query: String) -> (bool, Option<usize>) {
        if epoch != self.find_epoch || self.find_query == query {
            return (false, None);
        }
        self.find_query = query;
        self.find_match_idx = 0;
        let row = self.sync_page_for_active_find_match();
        (true, row)
    }

    pub fn step_find_match(&mut self, epoch: u64, delta: isize) -> Option<usize> {
        if epoch != self.find_epoch {
            return None;
        }
        let matches = self.active_find_matches();
        if matches.is_empty() {
            self.find_match_idx = 0;
            return None;
        }
        let len = matches.len() as isize;
        let current = (self.find_match_idx % matches.len()) as isize;
        let next = (current + delta).rem_euclid(len) as usize;
        self.find_match_idx = next;
        let zero_based = matches[next].saturating_sub(1);
        self.code_page = zero_based / VISIBLE_CODE_LINES_PER_PAGE;
        Some(zero_based % VISIBLE_CODE_LINES_PER_PAGE)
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
        if is_executable_file(meta) || meta.size_bytes > MAX_EXPORT_BYTES {
            return None;
        }
        match meta.viewer_kind {
            ViewerKind::Image | ViewerKind::Pdf | ViewerKind::Audio | ViewerKind::Video => None,
            ViewerKind::Binary => (self.active_tab == FileViewerTab::Hex)
                .then(|| {
                    self.raw_bytes
                        .as_deref()
                        .filter(|b| !b.is_empty())
                        .map(|b| format_hex_dump(b, MAX_HEX_PREVIEW_BYTES))
                })
                .flatten(),
            ViewerKind::Html
            | ViewerKind::Svg
            | ViewerKind::Markdown
            | ViewerKind::Csv
            | ViewerKind::Json
            | ViewerKind::Code
            | ViewerKind::Executable => self
                .text_content
                .clone()
                .or_else(|| self.sanitized_preview.clone()),
        }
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
    pub on_toggle_expand: Arc<dyn Fn() + Send + Sync>,
    pub on_copy: Arc<dyn Fn() + Send + Sync>,
    pub on_export: Arc<dyn Fn() + Send + Sync>,
    pub on_quicklook: Arc<dyn Fn() + Send + Sync>,
    pub on_page_table: Arc<dyn Fn(usize) + Send + Sync>,
    pub on_page_code: Arc<dyn Fn(usize) + Send + Sync>,
    pub on_find_step: Arc<dyn Fn(u64, isize) + Send + Sync>,
    pub on_retry: Arc<dyn Fn() + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

impl Default for FileViewerCallbacks {
    fn default() -> Self {
        Self {
            on_select_tab: Arc::new(|_| {}),
            on_approve_executable: Arc::new(|_, _, _| {}),
            on_open_lightbox: Arc::new(|| {}),
            on_toggle_expand: Arc::new(|| {}),
            on_copy: Arc::new(|| {}),
            on_export: Arc::new(|| {}),
            on_quicklook: Arc::new(|| {}),
            on_page_table: Arc::new(|_| {}),
            on_page_code: Arc::new(|_| {}),
            on_find_step: Arc::new(|_, _| {}),
            on_retry: Arc::new(|| {}),
            on_close: Arc::new(|| {}),
        }
    }
}

pub struct FileViewerFindInput {
    pub focus_handle: FocusHandle,
    composer: ComposerBuffer,
    display_lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    bounds: Option<Bounds<Pixels>>,
    caret_x: Option<Pixels>,
    synced_epoch: u64,
    on_change: Arc<dyn Fn(u64, String) + Send + Sync>,
    on_step: Arc<dyn Fn(u64, isize) + Send + Sync>,
}

impl FileViewerFindInput {
    pub fn new(palette: &'static ThemePalette, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            composer: ComposerBuffer::new(),
            display_lang: NaraDisplayLang::Ko,
            palette,
            bounds: None,
            caret_x: None,
            synced_epoch: 0,
            on_change: Arc::new(|_, _| {}),
            on_step: Arc::new(|_, _| {}),
        }
    }

    pub fn sync_state(
        &mut self,
        epoch: u64,
        query: &str,
        palette: &'static ThemePalette,
        lang: NaraDisplayLang,
        on_change: Arc<dyn Fn(u64, String) + Send + Sync>,
        on_step: Arc<dyn Fn(u64, isize) + Send + Sync>,
    ) {
        self.palette = palette;
        self.display_lang = lang;
        self.on_change = on_change;
        self.on_step = on_step;
        if self.synced_epoch != epoch {
            self.synced_epoch = epoch;
            self.composer = ComposerBuffer::new();
            if !query.is_empty() {
                self.composer.replace_text_in_range(None, query);
            }
        }
    }

    fn emit_change(&self) {
        (self.on_change)(self.synced_epoch, self.composer.text().to_string());
    }

    fn emit_step(&self, delta: isize) {
        (self.on_step)(self.synced_epoch, delta);
    }

    fn clear_and_emit(&mut self, cx: &mut Context<Self>) {
        self.composer = ComposerBuffer::new();
        self.emit_change();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        if is_primary_shortcut_modifier(mods) {
            if key.eq_ignore_ascii_case("v") {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let single = text.replace(['\r', '\n'], "");
                    self.composer.replace_text_in_range(None, &single);
                    self.emit_change();
                    cx.notify();
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("a") {
                self.composer.select_all();
                cx.notify();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("c") {
                let text = self
                    .composer
                    .selected_text()
                    .unwrap_or_else(|| self.composer.text().to_string());
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("x")
                && let Some(cut) = self.composer.cut_selected()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(cut));
                self.emit_change();
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if self.composer.is_composing() {
            return;
        }
        match key {
            "enter" if !mods.control && !mods.alt && !mods.platform => {
                self.emit_step(if mods.shift { -1 } else { 1 });
                cx.stop_propagation();
            }
            "escape" => {
                if !self.composer.text().is_empty() {
                    self.clear_and_emit(cx);
                    cx.stop_propagation();
                } else {
                    window.blur();
                }
            }
            "backspace" => {
                if self.composer.backspace() {
                    self.emit_change();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.composer.delete() {
                    self.emit_change();
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "left" => {
                self.composer.move_left();
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.composer.move_right();
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.composer.move_home();
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.composer.move_end();
                cx.notify();
                cx.stop_propagation();
            }
            _ => {
                if let Some(ch) = &event.keystroke.key_char
                    && !mods.control
                    && !mods.platform
                    && !mods.alt
                    && !ch.chars().all(char::is_control)
                {
                    let clean = ch.replace(['\r', '\n'], "");
                    self.composer.replace_text_in_range(None, &clean);
                    self.emit_change();
                    cx.notify();
                    cx.stop_propagation();
                }
            }
        }
    }
}

impl Focusable for FileViewerFindInput {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for FileViewerFindInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_text_in_range(range_utf16, &single);
        self.emit_change();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let single = new_text.replace(['\r', '\n'], "");
        self.composer.replace_and_mark_text_in_range(
            range_utf16,
            &single,
            new_selected_range_utf16,
        );
        self.emit_change();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.bounds.unwrap_or(element_bounds);
        let x = self.caret_x.unwrap_or_else(|| base.left());
        Some(Bounds::new(
            Point::new(x, base.top() + px(space::S1U)),
            size(px(space::S0_5U), px(type_scale::LH_UI)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct FileViewerFindElement {
    entity: Entity<FileViewerFindInput>,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_focused: bool,
}

impl IntoElement for FileViewerFindElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl FileViewerFindElement {
    fn style() -> SingleLineInputStyle {
        SingleLineInputStyle {
            height: component_size::CONTROL_SM,
            font_size: type_scale::UI,
            line_height: type_scale::LH_UI,
            pad_x: 0.0,
            pad_y: space::S1U,
            caret_height: type_scale::LH_UI,
        }
    }
}

impl Element for FileViewerFindElement {
    type RequestLayoutState = ();
    type PrepaintState = (ShapedLine, Pixels);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (
            request_single_line_input_layout(component_size::CONTROL_SM, window, cx),
            (),
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let (shaped, caret_x) = shape_single_line_input(
            bounds,
            SingleLineInputContent {
                palette: self.palette,
                placeholder: self.placeholder,
                text: &self.text,
                masked: false,
                selected: &self.selected,
                marked: self.marked.as_ref(),
            },
            Self::style(),
            window,
        );
        self.entity.update(cx, |input, _| {
            input.bounds = Some(bounds);
            input.caret_x = Some(caret_x);
        });
        (shaped, caret_x)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.entity.read(cx).focus_handle.clone();
        if self.is_focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.entity.clone()),
                cx,
            );
        }
        paint_single_line_input(
            bounds,
            prepaint.0.clone(),
            &self.text,
            false,
            self.selected.end,
            self.is_focused,
            self.palette,
            Self::style(),
            window,
            cx,
        );
    }
}

impl Render for FileViewerFindInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.palette;
        let is_focused = self.focus_handle.is_focused(window);
        let has_text = !self.composer.text().is_empty();
        let placeholder = self.display_lang.text("파일 안에서 찾기", "Find in file");
        let element = FileViewerFindElement {
            entity: cx.entity(),
            palette,
            placeholder,
            text: self.composer.text().to_string(),
            selected: self.composer.selected_range(),
            marked: self.composer.marked_range(),
            is_focused,
        };

        div()
            .id("fv-find-input")
            .w_full()
            .min_w_0()
            .whitespace_nowrap()
            .h(px(component_size::CONTROL_SM))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .px(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(palette.field_border(is_focused))
            .cursor_text()
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .child(icon_svg(
                IconName::Search,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(div().flex_1().min_w_0().child(element))
            .when(has_text, |row| {
                row.child(
                    div()
                        .id("fv-find-clear")
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.clear_and_emit(cx);
                            this.focus_handle.focus(window);
                        }))
                        .child(icon_svg(
                            IconName::Close,
                            component_size::ICON_SM,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
            })
    }
}

pub fn render_file_viewer(
    state: &FileViewerState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    find_input: Option<AnyElement>,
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
            find_input,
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
    let json_views = (meta.viewer_kind == ViewerKind::Json)
        .then(|| {
            state
                .text_content
                .as_deref()
                .map(|text| state.json_preview_cached(text))
        })
        .flatten();
    let is_notebook = json_views.as_ref().is_some_and(|v| v.notebook.is_some());
    let is_chart = !is_notebook && json_views.as_ref().is_some_and(|v| v.chart.is_some());
    let show_table_tab = meta.viewer_kind == ViewerKind::Csv
        || (meta.viewer_kind == ViewerKind::Json && !is_notebook);
    let show_preview_tab = matches!(
        meta.viewer_kind,
        ViewerKind::Html | ViewerKind::Svg | ViewerKind::Markdown | ViewerKind::Image
    ) || is_notebook
        || is_chart;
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
            if state.expanded {
                lang.text("복귀", "Restore")
            } else {
                lang.text("크게 보기", "Expand")
            },
            palette,
            move || on_open(),
        ));
    } else if !is_exec
        && state.load_state == FileViewerLoadState::Ready
        && matches!(
            meta.viewer_kind,
            ViewerKind::Html
                | ViewerKind::Svg
                | ViewerKind::Markdown
                | ViewerKind::Csv
                | ViewerKind::Json
        )
    {
        let on_expand = Arc::clone(&callbacks.on_toggle_expand);
        actions = actions.child(render_action_button(
            "fv-toggle-expand",
            if state.expanded {
                lang.text("복귀", "Restore")
            } else {
                lang.text("확대", "Expand")
            },
            palette,
            move || on_expand(),
        ));
    }
    if state.load_state == FileViewerLoadState::Ready && state.copyable_text().is_some() {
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
    find_input: Option<AnyElement>,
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
                render_source_with_find(text, state, palette, lang, scroll, find_input, callbacks)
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
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(render_safety_banner(
                        lang.text(
                            "수식은 실행하지 않고 문자로만 표시해요",
                            "Formulas are shown as text and never executed",
                        ),
                        false,
                        palette,
                    ))
                    .child(render_table_view(
                        &table,
                        state.table_page,
                        palette,
                        lang,
                        scroll,
                        &callbacks.on_page_table,
                    ))
                    .into_any_element()
            }
        }
        ViewerKind::Json => {
            let text = state.text_content.as_deref().unwrap_or("");
            let cached = state.json_preview_cached(text);
            if state.active_tab == FileViewerTab::Preview {
                if let Some(nb) = cached.notebook.as_deref() {
                    return render_notebook_preview(nb, palette, lang, scroll).into_any_element();
                }
                if let Some(chart) = cached.chart.as_deref() {
                    return render_chart_preview(chart, palette, lang, scroll).into_any_element();
                }
            }
            if state.active_tab == FileViewerTab::Table
                && let Some(table) = cached.table.as_deref()
            {
                return render_table_view(
                    table,
                    state.table_page,
                    palette,
                    lang,
                    scroll,
                    &callbacks.on_page_table,
                )
                .into_any_element();
            }
            let formatted = state.json_pretty_cached(text);
            render_source_with_find(
                formatted.as_str(),
                state,
                palette,
                lang,
                scroll,
                find_input,
                callbacks,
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
            let mut wrap = div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .flex_col()
                .child(render_safety_banner(banner_text, true, palette));
            if meta.viewer_kind == ViewerKind::Svg && state.active_tab == FileViewerTab::Preview {
                let summary = parse_svg_static_summary(
                    state
                        .text_content
                        .as_deref()
                        .or(state.sanitized_preview.as_deref())
                        .unwrap_or(""),
                );
                wrap = wrap.child(render_svg_static_summary_bar(
                    &summary,
                    state.svg_block_reason.as_deref(),
                    palette,
                    lang,
                ));
                if let Some(decoded) = state.decoded_image.as_ref() {
                    return wrap
                        .child(
                            div()
                                .id("fv-svg-stage")
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .w_full()
                                .p(px(space::S4U))
                                .bg(rgb(palette.sunk))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    img(gpui::ImageSource::Render(decoded.clone()))
                                        .w_full()
                                        .h_full()
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .into_any_element();
                }
            }
            wrap.child(render_source_with_find(
                content, state, palette, lang, scroll, find_input, callbacks,
            ))
            .into_any_element()
        }
        ViewerKind::Markdown => {
            let text = state.text_content.as_deref().unwrap_or("");
            if state.active_tab == FileViewerTab::Preview {
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(render_safety_banner(
                        lang.text(
                            "원시 HTML과 외부 이미지 자동 로드를 껐어요",
                            "Raw HTML and automatic external image loading are disabled",
                        ),
                        false,
                        palette,
                    ))
                    .child(render_markdown_preview(text, palette, scroll))
                    .into_any_element()
            } else {
                render_source_with_find(text, state, palette, lang, scroll, find_input, callbacks)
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
                let text = state.text_content.as_deref().unwrap_or("");
                let matches = find_line_matches(text, &state.find_query);
                let mut wrap = div().flex_1().min_h_0().w_full().flex().flex_col();
                if let Some(input) = find_input {
                    wrap = wrap.child(render_find_bar(
                        input,
                        &state.find_query,
                        matches.len(),
                        state.find_match_idx,
                        state.find_epoch,
                        palette,
                        lang,
                        &callbacks.on_find_step,
                    ));
                }
                return wrap.child(code_body).into_any_element();
            }
            let text = state.text_content.as_deref().unwrap_or("");
            render_source_with_find(text, state, palette, lang, scroll, find_input, callbacks)
                .into_any_element()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookCellKind {
    Markdown,
    Code,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookOutput {
    pub label: String,
    pub text: String,
    pub has_static_image: bool,
    pub image_indices: Vec<usize>,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookCell {
    pub kind: NotebookCellKind,
    pub execution_count: Option<u64>,
    pub source: String,
    pub outputs: Vec<NotebookOutput>,
}

#[derive(Debug, Clone)]
pub struct ParsedNotebook {
    pub cells: Vec<NotebookCell>,
    pub language: Option<String>,
    pub truncated: bool,
    pub stripped_active_output_count: usize,
    pub rendered_images: Vec<Arc<RenderImage>>,
}

pub fn is_notebook_path(path: &str) -> bool {
    path.trim().to_ascii_lowercase().ends_with(".ipynb")
}

fn is_notebook_meta(meta: &FileMetaResponse) -> bool {
    meta.viewer_kind == ViewerKind::Json
        && (meta
            .mime_type
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/x-ipynb+json")
            || is_notebook_path(&meta.path))
}

fn matches_raster_magic(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
        "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}

fn decode_notebook_raster_output(mime: &str, value: &Value) -> Option<Arc<RenderImage>> {
    let raw = json_string_or_lines(Some(value));
    let clean: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if clean.is_empty()
        || clean.len() > NOTEBOOK_MAX_IMAGE_BASE64_CHARS
        || !clean.len().is_multiple_of(4)
    {
        return None;
    }
    let bytes = crate::composer::decode_base64(&clean)?;
    if !matches_raster_magic(mime, &bytes) {
        return None;
    }
    decode_raster_preview_bytes(&bytes).ok()
}

fn json_string_or_lines(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect::<String>(),
        _ => String::new(),
    }
}

pub fn parse_notebook_preview(input: &str) -> Option<ParsedNotebook> {
    if input.len() as u64 > MAX_NOTEBOOK_PREVIEW_BYTES || input.contains('\0') {
        return None;
    }
    let value = parse_json_value_bounded(input)?;
    parse_notebook_preview_from_value(&value)
}

fn parse_notebook_preview_from_value(value: &Value) -> Option<ParsedNotebook> {
    let obj = value.as_object()?;
    if obj.get("nbformat").and_then(Value::as_u64) != Some(4) {
        return None;
    }
    let raw_cells = obj.get("cells")?.as_array()?;
    if raw_cells.is_empty() {
        return None;
    }
    let language = obj
        .get("metadata")
        .and_then(|m| m.get("language_info"))
        .and_then(|l| l.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut truncated = raw_cells.len() > MAX_NOTEBOOK_CELLS;
    let mut stripped_active_output_count = 0usize;
    let mut rendered_images: Vec<Arc<RenderImage>> = Vec::new();
    let mut cells = Vec::with_capacity(raw_cells.len().min(MAX_NOTEBOOK_CELLS));
    for raw in raw_cells.iter().take(MAX_NOTEBOOK_CELLS) {
        let Some(cell_obj) = raw.as_object() else {
            continue;
        };
        let kind = match cell_obj.get("cell_type").and_then(Value::as_str) {
            Some("markdown") => NotebookCellKind::Markdown,
            Some("code") => NotebookCellKind::Code,
            _ => NotebookCellKind::Raw,
        };
        let execution_count = cell_obj.get("execution_count").and_then(Value::as_u64);
        let source = json_string_or_lines(cell_obj.get("source"));
        let mut outputs = Vec::new();
        if let Some(raw_outputs) = cell_obj.get("outputs").and_then(Value::as_array) {
            if raw_outputs.len() > MAX_NOTEBOOK_OUTPUTS_PER_CELL {
                truncated = true;
            }
            for out in raw_outputs.iter().take(MAX_NOTEBOOK_OUTPUTS_PER_CELL) {
                let Some(out_obj) = out.as_object() else {
                    continue;
                };
                let output_type = out_obj
                    .get("output_type")
                    .and_then(Value::as_str)
                    .unwrap_or("output");
                match output_type {
                    "stream" => {
                        let name = out_obj
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("stdout");
                        outputs.push(NotebookOutput {
                            label: format!("stream ({name})"),
                            text: json_string_or_lines(out_obj.get("text")),
                            has_static_image: false,
                            image_indices: Vec::new(),
                            is_error: name == "stderr",
                        });
                    }
                    "execute_result" | "display_data" => {
                        let Some(data) = out_obj.get("data").and_then(Value::as_object) else {
                            continue;
                        };
                        for active_mime in ACTIVE_NOTEBOOK_MIMES {
                            if data.contains_key(*active_mime) {
                                stripped_active_output_count += 1;
                            }
                        }
                        let mut has_static_image = false;
                        let mut image_indices = Vec::new();
                        for raster_mime in ["image/png", "image/jpeg", "image/gif", "image/webp"] {
                            if let Some(raw_img) = data.get(raster_mime) {
                                has_static_image = true;
                                if rendered_images.len() < NOTEBOOK_MAX_IMAGES
                                    && let Some(img_handle) =
                                        decode_notebook_raster_output(raster_mime, raw_img)
                                {
                                    image_indices.push(rendered_images.len());
                                    rendered_images.push(img_handle);
                                } else {
                                    stripped_active_output_count += 1;
                                }
                            }
                        }
                        if let Some(raw_svg) = data.get("image/svg+xml") {
                            has_static_image = true;
                            let svg_text = json_string_or_lines(Some(raw_svg));
                            if rendered_images.len() < NOTEBOOK_MAX_IMAGES
                                && let Ok(img_handle) = decode_safe_svg_preview(&svg_text, None)
                            {
                                image_indices.push(rendered_images.len());
                                rendered_images.push(img_handle);
                            } else {
                                stripped_active_output_count += 1;
                            }
                        }
                        let text = data
                            .get("text/plain")
                            .map(|v| json_string_or_lines(Some(v)))
                            .unwrap_or_default();
                        if !text.is_empty() || !image_indices.is_empty() {
                            outputs.push(NotebookOutput {
                                label: output_type.to_string(),
                                text,
                                has_static_image,
                                image_indices,
                                is_error: false,
                            });
                        }
                    }
                    "error" => {
                        let ename = out_obj
                            .get("ename")
                            .and_then(Value::as_str)
                            .unwrap_or("Error");
                        let evalue = out_obj.get("evalue").and_then(Value::as_str).unwrap_or("");
                        outputs.push(NotebookOutput {
                            label: "error".to_string(),
                            text: if evalue.is_empty() {
                                ename.to_string()
                            } else {
                                format!("{ename}: {evalue}")
                            },
                            has_static_image: false,
                            image_indices: Vec::new(),
                            is_error: true,
                        });
                    }
                    _ => {}
                }
            }
        }
        cells.push(NotebookCell {
            kind,
            execution_count,
            source,
            outputs,
        });
    }
    Some(ParsedNotebook {
        cells,
        language,
        truncated,
        stripped_active_output_count,
        rendered_images,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartKpiItem {
    pub label: String,
    pub value: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartBarItem {
    pub label: String,
    pub value_label: String,
    pub ratio: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChartBarGroup {
    pub key: String,
    pub items: Vec<ChartBarItem>,
}

pub enum ParsedChart {
    InlineReport(Vec<ParsedInlineReportEntry>),
    Summary {
        title: Option<String>,
        as_of: Option<String>,
        kpis: Vec<ChartKpiItem>,
        groups: Vec<ChartBarGroup>,
        truncated: bool,
    },
}

fn format_chart_number(val: f64) -> String {
    if val == 0.0 {
        "0".to_string()
    } else {
        val.to_string()
    }
}

fn finite_chart_number(obj: &serde_json::Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
}

pub fn parse_chart_preview(input: &str) -> Option<ParsedChart> {
    let value = parse_json_value_bounded(input)?;
    parse_chart_preview_from_value(input, &value)
}

fn parse_chart_preview_from_value(input: &str, value: &Value) -> Option<ParsedChart> {
    if let Ok(compiled) = compile_inline_report_json(input, "fv-chart")
        && let Ok(wire_blocks) = compiled.to_genui_blocks_value()
    {
        let blocks =
            InlineGenUiBlock::list_from_item(&serde_json::json!({ "genuiBlocks": wire_blocks }));
        let entries = extract_inline_report_entries(&blocks);
        if !entries.is_empty() {
            return Some(ParsedChart::InlineReport(entries));
        }
    }
    let obj = value.as_object()?;
    let schema = obj.get("schema").and_then(Value::as_str).map(str::trim)?;
    if !CHART_SCHEMAS.contains(&schema) {
        return None;
    }
    let title = obj.get("title").and_then(Value::as_str).map(str::to_string);
    let as_of = obj.get("asOf").and_then(Value::as_str).map(str::to_string);
    let root_unit = obj
        .get("unit")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 24)
        .unwrap_or("");
    let mut truncated = false;
    let mut kpis = Vec::new();
    if let Some(raw_kpis) = obj.get("kpis").and_then(Value::as_array) {
        if raw_kpis.len() > MAX_CHART_KPIS {
            truncated = true;
        }
        for raw in raw_kpis.iter().take(MAX_CHART_KPIS) {
            let Some(kobj) = raw.as_object() else {
                continue;
            };
            let Some(label) = kobj.get("label").and_then(Value::as_str) else {
                continue;
            };
            let Some(val_str) = kobj
                .get("value")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .map(format_chart_number)
            else {
                continue;
            };
            let unit = kobj.get("unit").and_then(Value::as_str).unwrap_or("");
            let detail = kobj
                .get("delta")
                .or_else(|| kobj.get("baseline"))
                .or_else(|| kobj.get("note"))
                .and_then(Value::as_str)
                .map(str::to_string);
            kpis.push(ChartKpiItem {
                label: label.to_string(),
                value: format!("{val_str}{unit}"),
                detail,
            });
        }
    }
    let mut groups = Vec::new();
    for (key, val) in obj {
        if key == "kpis" {
            continue;
        }
        let Some(arr) = val.as_array() else {
            continue;
        };
        if arr.is_empty() || !arr.iter().all(Value::is_object) {
            continue;
        }
        if groups.len() >= MAX_CHART_GROUPS {
            truncated = true;
            break;
        }
        let is_breakdown = matches!(key.as_str(), "posterMix" | "breakdown");
        let group_unit = if is_breakdown { "" } else { root_unit };
        let mut raw_items: Vec<(String, f64, Option<f64>)> = Vec::new();
        if arr.len() > MAX_CHART_BARS_PER_GROUP {
            truncated = true;
        }
        for entry in arr.iter().take(MAX_CHART_BARS_PER_GROUP) {
            let Some(eobj) = entry.as_object() else {
                continue;
            };
            let Some(label) = eobj
                .get("name")
                .or_else(|| eobj.get("label"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let Some(metric) = (if is_breakdown {
                finite_chart_number(eobj, "copies")
                    .or_else(|| finite_chart_number(eobj, "value"))
                    .or_else(|| finite_chart_number(eobj, "count"))
            } else {
                finite_chart_number(eobj, "applications")
                    .or_else(|| finite_chart_number(eobj, "value"))
                    .or_else(|| finite_chart_number(eobj, "count"))
                    .or_else(|| finite_chart_number(eobj, "copies"))
            }) else {
                continue;
            };
            if metric < 0.0 {
                continue;
            }
            let pct = finite_chart_number(eobj, "sharePct")
                .or_else(|| finite_chart_number(eobj, "pct"))
                .or_else(|| finite_chart_number(eobj, "percent"));
            raw_items.push((label.to_string(), metric, pct));
        }
        if raw_items.is_empty() {
            continue;
        }
        let raw_max = raw_items
            .iter()
            .map(|(_, m, _)| *m)
            .fold(0.0_f64, f64::max);
        let max_val = if raw_max > 0.0 { raw_max } else { 1.0 };
        let items = raw_items
            .into_iter()
            .map(|(label, metric, pct)| {
                let ratio = (metric / max_val).clamp(0.0, 1.0) as f32;
                let value_label = match pct {
                    Some(p) => format!("{}{} ({:.1}%)", format_chart_number(metric), group_unit, p),
                    None => format!("{}{}", format_chart_number(metric), group_unit),
                };
                ChartBarItem {
                    label,
                    value_label,
                    ratio,
                }
            })
            .collect();
        groups.push(ChartBarGroup {
            key: key.clone(),
            items,
        });
    }
    if kpis.is_empty() && groups.is_empty() {
        return None;
    }
    Some(ParsedChart::Summary {
        title,
        as_of,
        kpis,
        groups,
        truncated,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SvgStaticSummary {
    pub view_box: Option<String>,
    pub width: Option<String>,
    pub height: Option<String>,
    pub blocked_script_marker: bool,
    pub blocked_external_ref: bool,
}

fn extract_xml_attr_value(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let pos = tag.find(&needle)?;
    let rest = tag[pos + needle.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let after = &rest[quote.len_utf8()..];
    let end = after.find(quote)?;
    let value = after[..end].trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub fn parse_svg_static_summary(input: &str) -> SvgStaticSummary {
    let lower = input.to_ascii_lowercase();
    let svg_tag = lower.find("<svg").and_then(|start| {
        let end = input[start..].find('>')?;
        Some(&input[start..start + end + 1])
    });
    let view_box = svg_tag.and_then(|t| extract_xml_attr_value(t, "viewBox"));
    let width = svg_tag.and_then(|t| extract_xml_attr_value(t, "width"));
    let height = svg_tag.and_then(|t| extract_xml_attr_value(t, "height"));
    let blocked_script_marker = lower.contains("<script")
        || lower.contains("javascript:")
        || lower.contains("onload=")
        || lower.contains("onerror=");
    let without_svg_ns = lower.replace("http://www.w3.org/2000/svg", "");
    let blocked_external_ref =
        without_svg_ns.contains("http://") || without_svg_ns.contains("https://");
    SvgStaticSummary {
        view_box,
        width,
        height,
        blocked_script_marker,
        blocked_external_ref,
    }
}

fn render_safety_banner(text: &'static str, warn: bool, palette: &'static ThemePalette) -> Div {
    let (bg, border_color, fg) = if warn {
        (
            palette.tint_bg(palette.needs),
            palette.tint_border(palette.needs),
            rgb(palette.needs),
        )
    } else {
        (rgb(palette.s2), rgba(palette.line), rgb(palette.fg2))
    };
    div()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .bg(bg)
        .border_b_1()
        .border_color(border_color)
        .text_size(px(type_scale::XS2))
        .text_color(fg)
        .child(text)
}

const SAFE_SVG_RENDER_TAGS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "title",
    "desc",
    "path",
    "circle",
    "ellipse",
    "rect",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
];

const BLOCKED_SVG_RENDER_TAGS: &[&str] = &[
    "script",
    "foreignobject",
    "iframe",
    "object",
    "embed",
    "style",
    "animate",
    "animatetransform",
    "animatemotion",
    "set",
    "feimage",
    "handler",
    "listener",
    "use",
    "image",
    "a",
    "filter",
    "mask",
    "pattern",
];

const SAFE_SVG_RENDER_ATTRS: &[&str] = &[
    "xmlns",
    "viewBox",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "d",
    "points",
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "transform",
    "clip-rule",
    "clip-path",
    "offset",
    "stop-color",
    "stop-opacity",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "textLength",
    "lengthAdjust",
    "id",
    "font-family",
    "font-size",
    "font-weight",
    "letter-spacing",
    "text-anchor",
    "dominant-baseline",
    "dx",
    "dy",
    "preserveAspectRatio",
    "version",
    "fx",
    "fy",
    "fr",
];

#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedSvgRenderInput {
    pub clean_svg: String,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub expected_width: u32,
    pub expected_height: u32,
}

fn parse_svg_px_length(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let num_str = trimmed
        .strip_suffix("px")
        .or_else(|| trimmed.strip_suffix("PX"))
        .or_else(|| trimmed.strip_suffix("Px"))
        .or_else(|| trimmed.strip_suffix("pX"))
        .unwrap_or(trimmed)
        .trim();
    if num_str.is_empty() {
        return None;
    }
    let mut saw_dot = false;
    let mut saw_digit = false;
    for b in num_str.bytes() {
        match b {
            b'0'..=b'9' => saw_digit = true,
            b'.' if !saw_dot => saw_dot = true,
            _ => return None,
        }
    }
    if !saw_digit {
        return None;
    }
    let val = num_str.parse::<f32>().ok()?;
    let max_dim = crate::media_preview::MAX_IMAGE_DIMENSION as f32;
    (val.is_finite() && val > 0.0 && val <= max_dim).then_some(val)
}

fn parse_svg_view_box(raw: &str) -> Option<(f32, f32)> {
    let parts: Vec<&str> = raw
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() != 4 {
        return None;
    }
    let min_x = parts[0].parse::<f32>().ok()?;
    let min_y = parts[1].parse::<f32>().ok()?;
    let vb_w = parts[2].parse::<f32>().ok()?;
    let vb_h = parts[3].parse::<f32>().ok()?;
    let max_dim = crate::media_preview::MAX_IMAGE_DIMENSION as f32;
    if !min_x.is_finite()
        || !min_y.is_finite()
        || !vb_w.is_finite()
        || !vb_h.is_finite()
        || vb_w <= 0.0
        || vb_h <= 0.0
        || vb_w > max_dim
        || vb_h > max_dim
    {
        return None;
    }
    Some((vb_w, vb_h))
}

fn escape_xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_xml_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn decode_strict_xml_entities(input: &str) -> Result<String, String> {
    if !input.contains('&') {
        return Ok(input.to_string());
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            return Err("비정상 XML 엔티티가 있어 SVG 그림을 차단했어요".to_string());
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if let Some(hex) = entity.strip_prefix("#x") => {
                let code = u32::from_str_radix(hex, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| "비정상 문자 참조가 있어 SVG 그림을 차단했어요".to_string())?;
                out.push(code);
            }
            _ if let Some(dec) = entity.strip_prefix('#') => {
                let code = dec
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| "비정상 문자 참조가 있어 SVG 그림을 차단했어요".to_string())?;
                out.push(code);
            }
            _ => return Err("허용되지 않은 XML 엔티티가 있어 SVG 그림을 차단했어요".to_string()),
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn is_safe_svg_fragment_ref(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed == "none" {
        return true;
    }
    let Some(inner) = trimmed
        .strip_prefix("url(")
        .and_then(|s| s.strip_suffix(')'))
    else {
        return false;
    };
    let Some(id) = inner.trim().strip_prefix('#') else {
        return false;
    };
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn svg_has_forbidden_value_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let without_ns = lower.replace("http://www.w3.org/2000/svg", "");
    lower.contains("javascript:")
        || lower.contains("vbscript:")
        || lower.contains("data:")
        || lower.contains("file://")
        || lower.contains("expression(")
        || lower.contains("@import")
        || without_ns.contains("http://")
        || without_ns.contains("https://")
}

fn parse_svg_tag_attrs(raw: &str) -> Result<Vec<(String, Option<String>)>, String> {
    let bytes = raw.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        if name.is_empty() {
            return Err("비정상 SVG 속성 구문이 있어 그림을 차단했어요".to_string());
        }
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err("닫히지 않은 SVG 속성값이 있어 그림을 차단했어요".to_string());
                }
                let v = raw[vstart..i].to_string();
                i += 1;
                Some(v)
            } else {
                let vstart = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                Some(raw[vstart..i].to_string())
            }
        } else {
            None
        };
        attrs.push((name, val));
    }
    Ok(attrs)
}

fn find_svg_tag_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn validate_svg_paint_attr(name: &str, decoded: &str) -> Result<(), String> {
    let lower = decoded.to_ascii_lowercase();
    if svg_has_forbidden_value_marker(&lower) {
        return Err("외부 또는 활성 참조가 포함되어 SVG 그림을 차단했어요".to_string());
    }
    if name == "clip-path" {
        if !is_safe_svg_fragment_ref(decoded) {
            return Err("허용되지 않은 clip-path 참조가 있어 SVG 그림을 차단했어요".to_string());
        }
        return Ok(());
    }
    if lower.contains("url(") {
        let first_token = decoded.split_whitespace().next().unwrap_or("");
        if !is_safe_svg_fragment_ref(first_token) {
            return Err("허용되지 않은 url() 참조가 있어 SVG 그림을 차단했어요".to_string());
        }
        let rest_lower = decoded[first_token.len()..].to_ascii_lowercase();
        if rest_lower.contains("url(") {
            return Err("복수 url() 참조가 있어 SVG 그림을 차단했어요".to_string());
        }
    }
    Ok(())
}

pub fn validate_and_sanitize_svg_for_render(
    input: &str,
) -> Result<ValidatedSvgRenderInput, String> {
    if input.len() as u64 > MAX_SVG_PREVIEW_BYTES {
        return Err("SVG 파일 크기가 2 MiB 제한을 넘어 그림을 차단했어요".to_string());
    }
    let trimmed = {
        let s = input.strip_prefix('\u{feff}').unwrap_or(input).trim_start();
        if let Some(after_xml) = s.strip_prefix("<?xml")
            && after_xml
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_whitespace())
            && let Some(end_rel) = after_xml.find("?>")
            && !after_xml[..end_rel].contains('<')
        {
            after_xml[end_rel + 2..].trim()
        } else {
            s.trim()
        }
    };
    if trimmed.is_empty() {
        return Err("비어 있는 SVG 파일이에요".to_string());
    }
    let mut clean = String::with_capacity(trimmed.len());
    let mut open_stack: Vec<&'static str> = Vec::new();
    let mut nodes = 0usize;
    let mut saw_root_svg = false;
    let mut root_width: Option<f32> = None;
    let mut root_height: Option<f32> = None;
    let mut root_view_box: Option<(f32, f32)> = None;
    let mut i = 0usize;

    while i < trimmed.len() {
        let Some(rel_lt) = trimmed[i..].find('<') else {
            let text = decode_strict_xml_entities(&trimmed[i..])?;
            if !text.trim().is_empty() && open_stack.is_empty() {
                return Err("SVG 루트 바깥 텍스트가 있어 그림을 차단했어요".to_string());
            }
            clean.push_str(&escape_xml_text(&text));
            break;
        };
        let lt = i + rel_lt;
        if lt > i {
            let text = decode_strict_xml_entities(&trimmed[i..lt])?;
            if !text.trim().is_empty() && open_stack.is_empty() {
                return Err("SVG 루트 바깥 텍스트가 있어 그림을 차단했어요".to_string());
            }
            clean.push_str(&escape_xml_text(&text));
        }
        if trimmed[lt..].starts_with("<!--") {
            let after = lt + 4;
            let Some(end_rel) = trimmed[after..].find("-->") else {
                return Err("닫히지 않은 SVG 주석이 있어 그림을 차단했어요".to_string());
            };
            i = after + end_rel + 3;
            continue;
        }
        if trimmed[lt..].starts_with("<!")
            || trimmed[lt..].starts_with("<?")
            || trimmed[lt..].starts_with("<![CDATA[")
        {
            return Err("XML 선언·DOCTYPE·ENTITY가 있어 SVG 그림을 차단했어요".to_string());
        }
        nodes += 1;
        if nodes > MAX_SVG_RENDER_NODES {
            return Err("SVG 요소 개수가 제한을 넘어 그림을 차단했어요".to_string());
        }
        let Some(gt) = find_svg_tag_end(trimmed, lt + 1) else {
            return Err("닫히지 않은 SVG 태그가 있어 그림을 차단했어요".to_string());
        };
        let inner = trimmed[lt + 1..gt].trim();
        i = gt + 1;
        if let Some(close_raw) = inner.strip_prefix('/') {
            let close_name = close_raw
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            let Some(top) = open_stack.pop() else {
                return Err("비정상 SVG 닫기 태그가 있어 그림을 차단했어요".to_string());
            };
            if !top.eq_ignore_ascii_case(&close_name) {
                return Err("SVG 태그 짝이 맞지 않아 그림을 차단했어요".to_string());
            }
            clean.push_str("</");
            clean.push_str(top);
            clean.push('>');
            continue;
        }
        let self_closing = inner.ends_with('/');
        let body = inner.strip_suffix('/').map(str::trim_end).unwrap_or(inner);
        let split_at = body
            .find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
            .unwrap_or(body.len());
        let raw_name = &body[..split_at];
        let raw_attrs = &body[split_at..];
        let tag_lower = raw_name.to_ascii_lowercase();
        if tag_lower.is_empty()
            || !tag_lower
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b':' || b == b'_')
        {
            return Err("비정상 SVG 태그 이름이 있어 그림을 차단했어요".to_string());
        }
        if BLOCKED_SVG_RENDER_TAGS.contains(&tag_lower.as_str()) || tag_lower.starts_with("fe") {
            return Err(format!(
                "보안상 차단된 SVG 요소(<{tag_lower}>)가 있어 그림을 표시하지 않았어요"
            ));
        }
        let Some(&canonical_tag) = SAFE_SVG_RENDER_TAGS
            .iter()
            .find(|t| t.eq_ignore_ascii_case(&tag_lower))
        else {
            return Err(format!(
                "지원되지 않는 SVG 요소(<{tag_lower}>)가 있어 원문으로 표시해요"
            ));
        };
        if canonical_tag == "svg" {
            if saw_root_svg || !open_stack.is_empty() {
                return Err("중첩된 <svg> 요소는 그림으로 표시하지 않아요".to_string());
            }
            saw_root_svg = true;
        } else if !saw_root_svg {
            return Err("루트 <svg> 요소가 없어 그림을 표시하지 않아요".to_string());
        }
        let mut emitted_attrs = String::new();
        let mut saw_xmlns = false;
        for (attr_name, attr_val) in parse_svg_tag_attrs(raw_attrs)? {
            if attr_name.starts_with("on")
                || matches!(
                    attr_name.as_str(),
                    "style"
                        | "href"
                        | "xlink:href"
                        | "src"
                        | "data"
                        | "formaction"
                        | "filter"
                        | "mask"
                )
            {
                return Err("활성·외부 SVG 속성이 있어 그림을 차단했어요".to_string());
            }
            let Some(&canonical_attr) = SAFE_SVG_RENDER_ATTRS
                .iter()
                .find(|a| a.eq_ignore_ascii_case(&attr_name))
            else {
                continue;
            };
            let Some(raw_val) = attr_val else {
                continue;
            };
            let decoded = decode_strict_xml_entities(&raw_val)?;
            if canonical_attr == "xmlns" {
                if canonical_tag == "svg" && decoded.trim() == "http://www.w3.org/2000/svg" {
                    saw_xmlns = true;
                    emitted_attrs.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
                } else {
                    return Err("허용되지 않은 SVG xmlns가 있어 그림을 차단했어요".to_string());
                }
                continue;
            }
            if matches!(canonical_attr, "fill" | "stroke" | "clip-path") {
                validate_svg_paint_attr(canonical_attr, &decoded)?;
            } else if svg_has_forbidden_value_marker(&decoded)
                || decoded.to_ascii_lowercase().contains("url(")
            {
                return Err("외부 또는 활성 참조가 포함되어 SVG 그림을 차단했어요".to_string());
            }
            if canonical_tag == "svg" {
                match canonical_attr {
                    "width" => {
                        root_width = Some(parse_svg_px_length(&decoded).ok_or_else(|| {
                            "SVG width 단위가 제한되거나 올바르지 않아 그림을 차단했어요"
                                .to_string()
                        })?);
                    }
                    "height" => {
                        root_height = Some(parse_svg_px_length(&decoded).ok_or_else(|| {
                            "SVG height 단위가 제한되거나 올바르지 않아 그림을 차단했어요"
                                .to_string()
                        })?);
                    }
                    "viewBox" => {
                        root_view_box = Some(parse_svg_view_box(&decoded).ok_or_else(|| {
                            "SVG viewBox 값이 제한되거나 올바르지 않아 그림을 차단했어요"
                                .to_string()
                        })?);
                    }
                    _ => {}
                }
            }
            emitted_attrs.push(' ');
            emitted_attrs.push_str(canonical_attr);
            emitted_attrs.push_str("=\"");
            emitted_attrs.push_str(&escape_xml_attr(&decoded));
            emitted_attrs.push('"');
        }
        if canonical_tag == "svg" && !saw_xmlns {
            emitted_attrs.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        }
        clean.push('<');
        clean.push_str(canonical_tag);
        clean.push_str(&emitted_attrs);
        if self_closing {
            clean.push_str(" />");
        } else {
            clean.push('>');
            open_stack.push(canonical_tag);
        }
    }

    if !saw_root_svg {
        return Err("루트 <svg> 요소가 없어 그림을 표시하지 않아요".to_string());
    }
    if !open_stack.is_empty() {
        return Err("닫히지 않은 SVG 태그가 있어 그림을 차단했어요".to_string());
    }
    let (eff_w, eff_h) = match (root_width, root_height, root_view_box) {
        (Some(w), Some(h), _) => (w, h),
        (Some(_), None, _) | (None, Some(_), _) => {
            return Err("SVG width와 height가 함께 지정되지 않아 그림을 차단했어요".to_string());
        }
        (None, None, Some((vb_w, vb_h))) => (vb_w, vb_h),
        (None, None, None) => {
            return Err(
                "SVG 크기 정보(viewBox 또는 width/height)가 없어 그림을 차단했어요".to_string(),
            );
        }
    };
    let max_dim = eff_w.max(eff_h);
    let min_dim = eff_w.min(eff_h);
    if min_dim <= 0.0 || max_dim / min_dim > MAX_SVG_ASPECT_RATIO {
        return Err("SVG 가로·세로 비율이 8:1 제한을 넘어 그림을 차단했어요".to_string());
    }
    let scale = (MAX_SVG_RENDER_EDGE_PX / eff_w)
        .min(MAX_SVG_RENDER_EDGE_PX / eff_h)
        .min(MAX_SVG_RENDER_SCALE);
    if !scale.is_finite() || scale <= 0.0 {
        return Err("SVG 축척 계산이 올바르지 않아 그림을 차단했어요".to_string());
    }
    let expected_width = (eff_w * scale) as u32;
    let expected_height = (eff_h * scale) as u32;
    if expected_width == 0
        || expected_height == 0
        || expected_width as f32 > MAX_SVG_RENDER_EDGE_PX
        || expected_height as f32 > MAX_SVG_RENDER_EDGE_PX
        || (expected_width as u64).saturating_mul(expected_height as u64) > MAX_SVG_RENDER_PIXELS
    {
        return Err("SVG 렌더 픽셀 수가 1024×1024 제한을 넘어 그림을 차단했어요".to_string());
    }
    Ok(ValidatedSvgRenderInput {
        clean_svg: clean,
        width: eff_w,
        height: eff_h,
        scale,
        expected_width,
        expected_height,
    })
}

fn swap_rgba_pa_to_bgra(pixel: &mut [u8]) {
    pixel.swap(0, 2);
    if pixel[3] > 0 {
        let a = pixel[3] as f32 / 255.0;
        pixel[0] = ((pixel[0] as f32 / a).round()).clamp(0.0, 255.0) as u8;
        pixel[1] = ((pixel[1] as f32 / a).round()).clamp(0.0, 255.0) as u8;
        pixel[2] = ((pixel[2] as f32 / a).round()).clamp(0.0, 255.0) as u8;
    }
}

fn safe_svg_usvg_options() -> resvg::usvg::Options<'static> {
    static SVG_FONT_DB: LazyLock<Arc<resvg::usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut db = resvg::usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    });
    let default_font_resolver = resvg::usvg::FontResolver::default_font_selector();
    resvg::usvg::Options {
        resources_dir: None,
        image_href_resolver: resvg::usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        font_resolver: resvg::usvg::FontResolver {
            select_font: Box::new(
                move |font: &resvg::usvg::Font, db: &mut Arc<resvg::usvg::fontdb::Database>| {
                    if db.is_empty() {
                        *db = SVG_FONT_DB.clone();
                    }
                    default_font_resolver(font, db)
                },
            ),
            select_fallback: resvg::usvg::FontResolver::default_fallback_selector(),
        },
        ..Default::default()
    }
}

pub fn decode_safe_svg_preview(
    sanitized_svg: &str,
    _raw_svg: Option<&str>,
) -> Result<Arc<RenderImage>, String> {
    let validated = validate_and_sanitize_svg_for_render(sanitized_svg)?;
    let opts = safe_svg_usvg_options();
    let tree = resvg::usvg::Tree::from_str(&validated.clean_svg, &opts)
        .map_err(|err| format!("SVG 그림을 해석하지 못했어요: {err}"))?;
    let svg_size = tree.size();
    let tree_w = svg_size.width();
    let tree_h = svg_size.height();
    let max_dim = crate::media_preview::MAX_IMAGE_DIMENSION as f32;
    if !tree_w.is_finite()
        || !tree_h.is_finite()
        || tree_w <= 0.0
        || tree_h <= 0.0
        || tree_w > max_dim
        || tree_h > max_dim
        || tree_w.max(tree_h) / tree_w.min(tree_h) > MAX_SVG_ASPECT_RATIO
    {
        return Err("SVG 크기·비율이 제한을 넘어 그림을 차단했어요".to_string());
    }
    let scale = (MAX_SVG_RENDER_EDGE_PX / tree_w)
        .min(MAX_SVG_RENDER_EDGE_PX / tree_h)
        .min(MAX_SVG_RENDER_SCALE);
    if !scale.is_finite() || scale <= 0.0 {
        return Err("SVG 축척 계산이 올바르지 않아 그림을 차단했어요".to_string());
    }
    let out_w = (tree_w * scale) as u32;
    let out_h = (tree_h * scale) as u32;
    if out_w == 0
        || out_h == 0
        || out_w as f32 > MAX_SVG_RENDER_EDGE_PX
        || out_h as f32 > MAX_SVG_RENDER_EDGE_PX
        || (out_w as u64).saturating_mul(out_h as u64) > MAX_SVG_RENDER_PIXELS
    {
        return Err("SVG 렌더 픽셀 수가 1024×1024 제한을 넘어 그림을 차단했어요".to_string());
    }
    let mut pixmap = resvg::tiny_skia::Pixmap::new(out_w, out_h)
        .ok_or_else(|| "SVG 픽스맵을 만들지 못했어요".to_string())?;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    let w = pixmap.width();
    let h = pixmap.height();
    if w == 0
        || h == 0
        || w as f32 > MAX_SVG_RENDER_EDGE_PX
        || h as f32 > MAX_SVG_RENDER_EDGE_PX
        || (w as u64).saturating_mul(h as u64) > MAX_SVG_RENDER_PIXELS
    {
        return Err("SVG 출력 픽셀 크기가 제한을 넘어 그림을 차단했어요".to_string());
    }
    let mut buffer = image::ImageBuffer::from_raw(w, h, pixmap.take())
        .ok_or_else(|| "SVG 픽셀 버퍼를 만들지 못했어요".to_string())?;
    for pixel in buffer.chunks_exact_mut(4) {
        swap_rgba_pa_to_bgra(pixel);
    }
    Ok(Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])))
}

fn render_svg_static_summary_bar(
    summary: &SvgStaticSummary,
    block_reason: Option<&str>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Div {
    let mut meta_parts = Vec::new();
    if let Some(vb) = &summary.view_box {
        meta_parts.push(format!("viewBox {vb}"));
    }
    if let Some(w) = &summary.width {
        meta_parts.push(format!("width {w}"));
    }
    if let Some(h) = &summary.height {
        meta_parts.push(format!("height {h}"));
    }
    if summary.blocked_script_marker {
        meta_parts.push(
            lang.text("스크립트 표식 차단", "Script marker blocked")
                .to_string(),
        );
    }
    if summary.blocked_external_ref {
        meta_parts.push(
            lang.text("외부 참조 차단", "External reference blocked")
                .to_string(),
        );
    }
    if let Some(reason) = block_reason {
        meta_parts.push(reason.to_string());
    }
    let text = if meta_parts.is_empty() {
        lang.text("SVG 정적 원문 보기", "Static SVG source view")
            .to_string()
    } else {
        meta_parts.join(" · ")
    };
    div()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .bg(rgb(palette.s1))
        .border_b_1()
        .border_color(rgba(palette.line))
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg3))
        .child(text)
}

fn render_notebook_preview(
    nb: &ParsedNotebook,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
) -> Div {
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .p(px(space::S3U))
        .gap(px(space::S3U));
    if nb.truncated {
        col = col.child(render_safety_banner(
            lang.text(
                "노트북이 커서 앞부분 셀과 출력만 표시해요.",
                "Notebook exceeded limits; showing initial cells and outputs only.",
            ),
            false,
            palette,
        ));
    }
    let total = nb.cells.len();
    for (idx, cell) in nb.cells.iter().enumerate() {
        let tag = match cell.kind {
            NotebookCellKind::Markdown => "Markdown".to_string(),
            NotebookCellKind::Code => match cell.execution_count {
                Some(n) => format!("In [{n}]"),
                None => "Code".to_string(),
            },
            NotebookCellKind::Raw => "Raw".to_string(),
        };
        let meta_label = match cell.kind {
            NotebookCellKind::Markdown => {
                format!("{} {} / {}", lang.text("셀", "Cell"), idx + 1, total)
            }
            NotebookCellKind::Code => {
                let lang_name = nb.language.as_deref().unwrap_or("code");
                format!(
                    "{lang_name} · {}",
                    lang.text("저장된 셀 (실행 안 함)", "Saved cell (not executed)")
                )
            }
            NotebookCellKind::Raw => lang.text("원시 셀", "Raw cell").to_string(),
        };
        let mut card = div()
            .w_full()
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.line))
            .p(px(space::S3U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(tag),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(meta_label),
                    ),
            );
        if cell.kind == NotebookCellKind::Code {
            card = card.child(
                div()
                    .w_full()
                    .p(px(space::S2U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.sunk))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .child(SharedString::from(cell.source.clone())),
            );
        } else {
            card = card.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg2))
                    .child(SharedString::from(cell.source.clone())),
            );
        }
        for out in &cell.outputs {
            let text_color = if out.is_error {
                rgb(palette.failed)
            } else {
                rgb(palette.fg2)
            };
            let mut out_box = div()
                .w_full()
                .p(px(space::S2U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_l(px(border::FOCUS))
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(out.label.clone()),
                );
            if !out.text.is_empty() {
                out_box = out_box.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(text_color)
                        .child(SharedString::from(out.text.clone())),
                );
            }
            for &img_idx in &out.image_indices {
                if let Some(rendered_img) = nb.rendered_images.get(img_idx) {
                    out_box = out_box.child(
                        div()
                            .w_full()
                            .h(px(dim::legacy::D200))
                            .p(px(space::S2U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.sunk))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                img(gpui::ImageSource::Render(rendered_img.clone()))
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain),
                            ),
                    );
                }
            }
            if out.has_static_image && out.image_indices.is_empty() {
                out_box = out_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "저장된 정적 이미지 출력이 포함되어 있어요 (실행 차단 · 원문에서 확인)",
                            "Contains saved static image output (execution blocked; view source)",
                        )),
                );
            }
            card = card.child(out_box);
        }
        col = col.child(card);
    }
    let mut wrap = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(render_safety_banner(
            lang.text(
                "저장된 결과만 보여 줘요. 코드는 실행하지 않아요.",
                "Showing saved outputs only. Code is not executed.",
            ),
            false,
            palette,
        ));
    if nb.stripped_active_output_count > 0 {
        let notice = if matches!(lang, NaraDisplayLang::En) {
            format!(
                "Excluded {} active or invalid output(s) for safety.",
                nb.stripped_active_output_count
            )
        } else {
            format!(
                "보안상 활성·검증 실패 출력 {}건을 제외했어요.",
                nb.stripped_active_output_count
            )
        };
        wrap = wrap.child(
            div()
                .flex_shrink_0()
                .px(px(space::S3U))
                .py(px(space::S2U))
                .bg(palette.tint_bg(palette.needs))
                .border_b_1()
                .border_color(palette.tint_border(palette.needs))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.needs))
                .child(notice),
        );
    }
    wrap.child(
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(render_block_scroll_viewport(
                "fv-notebook-scroll",
                scroll,
                col,
            )),
    )
}

fn render_chart_preview(
    chart: &ParsedChart,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
) -> Div {
    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .p(px(space::S3U))
        .gap(px(space::S3U));
    match chart {
        ParsedChart::InlineReport(entries) => {
            col = col.child(crate::inline_report_view::render_inline_report_group(
                0, entries, palette, true, None,
            ));
        }
        ParsedChart::Summary {
            title,
            as_of,
            kpis,
            groups,
            truncated,
        } => {
            if let Some(t) = title {
                col = col.child(
                    div()
                        .text_size(px(type_scale::TITLE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(t.clone()),
                );
            }
            if let Some(ts) = as_of {
                col = col.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(ts.clone()),
                );
            }
            if *truncated {
                col = col.child(render_safety_banner(
                    lang.text(
                        "차트 항목이 많아 일부만 표시해요.",
                        "Chart exceeded limits; showing partial items only.",
                    ),
                    false,
                    palette,
                ));
            }
            if !kpis.is_empty() {
                let mut kpi_row = div().w_full().flex().flex_wrap().gap(px(space::S2U));
                for kpi in kpis {
                    let mut card = div()
                        .flex_1()
                        .min_w(px(dim::legacy::D80))
                        .p(px(space::S3U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s1))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(kpi.label.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(kpi.value.clone()),
                        );
                    if let Some(detail) = &kpi.detail {
                        card = card.child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(detail.clone()),
                        );
                    }
                    kpi_row = kpi_row.child(card);
                }
                col = col.child(kpi_row);
            }
            for group in groups {
                let mut section = div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .border(px(border::HAIRLINE))
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(group.key.clone()),
                    );
                for item in &group.items {
                    section = section.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(space::S2U))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .truncate()
                                            .child(item.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(item.value_label.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(space::S2U))
                                    .rounded(px(radius::XS))
                                    .bg(rgb(palette.s3))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(relative(item.ratio))
                                            .rounded(px(radius::XS))
                                            .bg(rgb(palette.done)),
                                    ),
                            ),
                    );
                }
                col = col.child(section);
            }
        }
    }
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .child(render_safety_banner(
            lang.text(
                "저장된 집계 데이터로 그린 읽기 전용 차트예요",
                "Read-only chart rendered from saved data",
            ),
            false,
            palette,
        ))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(render_block_scroll_viewport("fv-chart-scroll", scroll, col)),
        )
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

fn render_find_bar(
    find_input: AnyElement,
    find_query: &str,
    match_count: usize,
    active_match_idx: usize,
    find_epoch: u64,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    on_step: &Arc<dyn Fn(u64, isize) + Send + Sync>,
) -> Div {
    let has_query = !find_query.trim().is_empty();
    let mut bar = div()
        .flex_shrink_0()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .bg(rgb(palette.s1))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .child(div().flex_1().min_w_0().child(find_input));

    if has_query {
        let count_text = if match_count > 0 {
            format!("{} / {}", (active_match_idx % match_count) + 1, match_count)
        } else {
            lang.text("일치 없음", "No matches").to_string()
        };
        let can_step = match_count > 0;
        let on_prev = Arc::clone(on_step);
        let on_next = Arc::clone(on_step);
        bar = bar.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .id("fv-find-count")
                        .flex_shrink_0()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child(count_text),
                )
                .child(render_find_step_button(
                    "fv-find-prev",
                    "↑",
                    can_step,
                    palette,
                    move || {
                        if can_step {
                            on_prev(find_epoch, -1);
                        }
                    },
                ))
                .child(render_find_step_button(
                    "fv-find-next",
                    "↓",
                    can_step,
                    palette,
                    move || {
                        if can_step {
                            on_next(find_epoch, 1);
                        }
                    },
                )),
        );
    }
    bar
}

fn render_find_step_button(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    let mut btn = div()
        .id(id)
        .flex_shrink_0()
        .size(px(component_size::CONTROL_SM))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if enabled {
            rgb(palette.fg2)
        } else {
            rgb(palette.fg4)
        })
        .child(label);
    if enabled {
        btn = btn
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s3)))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                on_click();
            });
    }
    btn
}

struct CodeLinesFindView<'a> {
    bar: Option<Div>,
    matches: &'a [usize],
    active_line: Option<usize>,
}

fn render_source_with_find(
    text: &str,
    state: &FileViewerState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    find_input: Option<AnyElement>,
    callbacks: &FileViewerCallbacks,
) -> Div {
    let matches = find_line_matches(text, &state.find_query);
    let active_line = if matches.is_empty() {
        None
    } else {
        Some(matches[state.find_match_idx % matches.len()])
    };
    let find_bar = find_input.map(|input| {
        render_find_bar(
            input,
            &state.find_query,
            matches.len(),
            state.find_match_idx,
            state.find_epoch,
            palette,
            lang,
            &callbacks.on_find_step,
        )
    });
    render_code_lines_with_find(
        text,
        state.code_page,
        palette,
        lang,
        scroll,
        &callbacks.on_page_code,
        CodeLinesFindView {
            bar: find_bar,
            matches: &matches,
            active_line,
        },
    )
}

fn render_code_lines(
    text: &str,
    page: usize,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    on_page: &Arc<dyn Fn(usize) + Send + Sync>,
) -> Div {
    render_code_lines_with_find(
        text,
        page,
        palette,
        lang,
        scroll,
        on_page,
        CodeLinesFindView {
            bar: None,
            matches: &[],
            active_line: None,
        },
    )
}

fn render_code_lines_with_find(
    text: &str,
    page: usize,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    scroll: &ScrollHandle,
    on_page: &Arc<dyn Fn(usize) + Send + Sync>,
    find: CodeLinesFindView<'_>,
) -> Div {
    let lines = split_code_lines(text);
    let total_pages = lines.len().div_ceil(VISIBLE_CODE_LINES_PER_PAGE).max(1);
    let clamped_page = page.min(total_pages - 1);
    let start = clamped_page * VISIBLE_CODE_LINES_PER_PAGE;
    let end = (start + VISIBLE_CODE_LINES_PER_PAGE).min(lines.len());
    let mut scroll_col = div()
        .id("fv-code-scroll")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .p(px(space::S3U))
        .gap(px(space::S0_5U));
    for (offset, line) in lines[start..end].iter().enumerate() {
        let line_no = start + offset + 1;
        let is_active = find.active_line == Some(line_no);
        let is_match = !is_active && find.matches.binary_search(&line_no).is_ok();
        let mut row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_start()
            .gap(px(space::S3U))
            .px(px(space::S1U))
            .rounded(px(radius::XS))
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS2));
        if is_active {
            row = row
                .bg(palette.tint_bg(palette.needs))
                .border_l(px(border::FOCUS))
                .border_color(palette.tint_border(palette.needs));
        } else if is_match {
            row = row.bg(rgb(palette.s2));
        }
        scroll_col = scroll_col.child(
            row.child(
                div()
                    .flex_shrink_0()
                    .w(px(space::S8U))
                    .text_color(if is_active {
                        rgb(palette.needs)
                    } else if is_match {
                        rgb(palette.fg2)
                    } else {
                        rgb(palette.fg4)
                    })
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
    let mut wrap = div().flex_1().min_h_0().w_full().flex().flex_col();
    if let Some(bar) = find.bar {
        wrap = wrap.child(bar);
    }
    wrap = wrap.child(scroll_col);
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

    #[test]
    fn notebook_preview_parses_saved_cells_without_execution() {
        let raw = r##"{
            "nbformat": 4,
            "metadata": { "language_info": { "name": "python" } },
            "cells": [
                { "cell_type": "markdown", "source": ["# Title\n", "Body"] },
                {
                    "cell_type": "code",
                    "execution_count": 2,
                    "source": ["print(1)"],
                    "outputs": [
                        { "output_type": "stream", "name": "stdout", "text": ["1\n"] },
                        { "output_type": "display_data", "data": { "text/plain": ["fig"], "image/svg+xml": ["<svg></svg>"] } },
                        { "output_type": "error", "ename": "ValueError", "evalue": "bad" }
                    ]
                }
            ]
        }"##;
        let nb = parse_notebook_preview(raw).expect("notebook");
        assert_eq!(nb.language.as_deref(), Some("python"));
        assert_eq!(nb.cells.len(), 2);
        assert_eq!(nb.cells[0].kind, NotebookCellKind::Markdown);
        assert_eq!(nb.cells[1].execution_count, Some(2));
        assert_eq!(nb.cells[1].outputs.len(), 3);
        assert!(nb.cells[1].outputs[1].has_static_image);
        assert!(nb.cells[1].outputs[2].is_error);
        assert!(parse_notebook_preview(r#"{"cells":[]}"#).is_none());
    }

    #[test]
    fn chart_preview_parses_inline_report_and_nara_report_v1() {
        let inline_json = r#"{"version":1,"title":"지표","source":"ci","asOf":"2026-12-30T00:00:00Z","kpis":[{"label":"통과","value":3,"unit":"건"}]}"#;
        assert!(matches!(
            parse_chart_preview(inline_json),
            Some(ParsedChart::InlineReport(_))
        ));

        let summary_json = r#"{
            "schema": "nara.report.v1",
            "title": "집계",
            "asOf": "2026-12-31 01:00",
            "kpis": [{ "label": "합계", "value": 10, "unit": "건", "delta": "+2" }],
            "channels": [{ "name": "A", "applications": 7, "sharePct": 70.0 }]
        }"#;
        match parse_chart_preview(summary_json).expect("summary chart") {
            ParsedChart::Summary {
                title,
                kpis,
                groups,
                ..
            } => {
                assert_eq!(title.as_deref(), Some("집계"));
                assert_eq!(kpis.len(), 1);
                assert_eq!(groups.len(), 1);
                assert_eq!(groups[0].items[0].value_label, "7 (70.0%)");
            }
            ParsedChart::InlineReport(_) => panic!("expected summary chart"),
        }
        assert!(parse_chart_preview(r#"[{"a":1}]"#).is_none());
    }

    #[test]
    fn svg_static_summary_detects_dimensions_and_active_markers() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 560" width="420" height="560"><script>alert(1)</script><image href="https://example.com/x.png"/></svg>"#;
        let summary = parse_svg_static_summary(svg);
        assert_eq!(summary.view_box.as_deref(), Some("0 0 420 560"));
        assert_eq!(summary.width.as_deref(), Some("420"));
        assert_eq!(summary.height.as_deref(), Some("560"));
        assert!(summary.blocked_script_marker);
        assert!(summary.blocked_external_ref);
    }

    #[test]
    fn copyable_text_excludes_non_text_binary_and_image_paths() {
        let mut state = FileViewerState::new(true);
        state.meta = Some(FileMetaResponse {
            exists: true,
            path: "img.png".to_string(),
            name: "img.png".to_string(),
            size_bytes: 16,
            etag: "\"aaaaaaaaaaaaaaaa\"".to_string(),
            viewer_kind: ViewerKind::Image,
            mime_type: "image/png".to_string(),
            is_executable: false,
            previewable: true,
            max_preview_bytes: MAX_IMAGE_PREVIEW_BYTES,
        });
        assert_eq!(state.copyable_text(), None);

        state.meta = Some(FileMetaResponse {
            exists: true,
            path: "doc.svg".to_string(),
            name: "doc.svg".to_string(),
            size_bytes: 12,
            etag: "\"bbbbbbbbbbbbbbbb\"".to_string(),
            viewer_kind: ViewerKind::Svg,
            mime_type: "image/svg+xml".to_string(),
            is_executable: false,
            previewable: true,
            max_preview_bytes: MAX_SVG_PREVIEW_BYTES,
        });
        state.text_content = Some("<svg></svg>".to_string());
        assert_eq!(state.copyable_text().as_deref(), Some("<svg></svg>"));
    }

    #[test]
    fn svg_render_validator_bounds_size_ratio_and_blocks_unsafe_markup() {
        let valid = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 560" role="img"><rect width="420" height="560" fill="#F6F3EC"/><circle cx="210" cy="238" r="88" fill="#EF8662" opacity="0.82"/></svg>"##;
        let out = validate_and_sanitize_svg_for_render(valid).expect("valid svg");
        assert_eq!(out.width, 420.0);
        assert_eq!(out.height, 560.0);
        assert!(out.expected_width <= 1024);
        assert!(out.expected_height <= 1024);
        assert!(
            (out.expected_width as u64) * (out.expected_height as u64) <= MAX_SVG_RENDER_PIXELS
        );
        assert!(!out.clean_svg.contains("role="));

        let extreme_height = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 100000" width="1" height="100000"></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(extreme_height).is_err());

        let extreme_ratio =
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 200"></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(extreme_ratio).is_err());

        let with_image = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><image href="/etc/passwd"/></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_image).is_err());

        let with_script = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><script>alert(1)</script></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_script).is_err());

        let with_doctype = r#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_doctype).is_err());

        let bad_unit =
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100cm" height="100cm"></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(bad_unit).is_err());

        let partial_size = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100"></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(partial_size).is_err());

        let with_external_url = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="10" height="10" fill="url(https://evil.example/g)"/></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_external_url).is_err());

        let nested_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><svg viewBox="0 0 10 10"></svg></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(nested_svg).is_err());

        let with_filter = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><filter id="f"><feGaussianBlur stdDeviation="5"/></filter></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_filter).is_err());

        let with_unknown_entity = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><text>&secret;</text></svg>"#;
        assert!(validate_and_sanitize_svg_for_render(with_unknown_entity).is_err());
    }

    #[test]
    fn find_line_matches_handles_bom_crlf_unicode_and_whitespace() {
        let text = "\u{feff}Header\r\nAlpha Item\r\n한글 검색 줄\r\nalpha two\n";
        assert_eq!(find_line_matches(text, ""), Vec::<usize>::new());
        assert_eq!(find_line_matches(text, "   "), Vec::<usize>::new());
        assert_eq!(find_line_matches(text, " alpha "), vec![2, 4]);
        assert_eq!(find_line_matches(text, "검색"), vec![3]);
        assert_eq!(find_line_matches(text, "missing"), Vec::<usize>::new());
    }

    #[test]
    fn file_viewer_find_steps_across_pages_and_respects_read_only_and_kind_gates() {
        let mut state = FileViewerState::new(false);
        let etag = "\"eeeeeeeeeeeeeeee\"";
        let g = state.begin_open("p1".to_string(), "notes/out.md".to_string());
        let mut md = sample_meta(ViewerKind::Markdown, false, etag);
        md.path = "notes/out.md".to_string();
        md.previewable = true;
        let _ = state.apply_meta_result(g, Ok(md));
        let mut lines = vec!["first".to_string(); VISIBLE_CODE_LINES_PER_PAGE + 5];
        lines[1] = "target zero".to_string();
        lines[VISIBLE_CODE_LINES_PER_PAGE] = "Target page2".to_string();
        let body = lines.join("\n");
        let _ = state.apply_raw_result(g, etag, Ok((etag.to_string(), body.into_bytes())));

        assert!(!can_export_file(
            state.meta.as_ref().expect("meta"),
            state.allow_export
        ));
        assert!(state.searchable_source_text().is_none());
        let _ = state.select_tab_source_request(FileViewerTab::Source);
        assert!(state.searchable_source_text().is_some());

        let epoch = state.find_epoch;
        assert_eq!(
            state.apply_find_query(epoch, "target".to_string()),
            (true, Some(1))
        );
        assert_eq!(state.code_page, 0);
        assert_eq!(state.step_find_match(epoch, 1), Some(0));
        assert_eq!(state.code_page, 1);
        assert_eq!(state.find_match_idx, 1);
        assert_eq!(state.step_find_match(epoch, -1), Some(1));
        assert_eq!(state.code_page, 0);
        assert_eq!(state.find_match_idx, 0);
        assert_eq!(state.step_find_match(epoch, -1), Some(0));
        assert_eq!(state.code_page, 1);
        assert_eq!(state.find_match_idx, 1);

        let svg_g = state.begin_open("p1".to_string(), "art.svg".to_string());
        assert_ne!(state.find_epoch, epoch);
        assert!(state.find_query.is_empty());
        assert_eq!(state.find_match_idx, 0);
        assert_eq!(
            state.apply_find_query(epoch, "stale".to_string()),
            (false, None)
        );
        assert_eq!(state.step_find_match(epoch, 1), None);

        let mut svg = sample_meta(ViewerKind::Svg, false, etag);
        svg.path = "art.svg".to_string();
        svg.previewable = true;
        let _ = state.apply_meta_result(svg_g, Ok(svg));
        let _ = state.apply_raw_result(
            svg_g,
            etag,
            Ok((etag.to_string(), b"<svg><text>poster</text></svg>".to_vec())),
        );
        assert!(state.searchable_source_text().is_some());
        state.decoded_image = Some(Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(1, 1),
        )])));
        assert!(state.searchable_source_text().is_none());
        let _ = state.select_tab_source_request(FileViewerTab::Source);
        assert!(state.searchable_source_text().is_some());

        let img_g = state.begin_open("p1".to_string(), "photo.png".to_string());
        let mut img = sample_meta(ViewerKind::Image, false, etag);
        img.path = "photo.png".to_string();
        img.previewable = true;
        let _ = state.apply_meta_result(img_g, Ok(img));
        state.load_state = FileViewerLoadState::Ready;
        assert!(state.searchable_source_text().is_none());
    }

    #[test]
    fn file_viewer_find_clears_on_file_conflict_revocation_and_close() {
        let mut state = FileViewerState::new(false);
        let etag = "\"ffffffffffffffff\"";
        let g = state.begin_open("p1".to_string(), "a.txt".to_string());
        let mut meta = sample_meta(ViewerKind::Code, false, etag);
        meta.path = "a.txt".to_string();
        meta.previewable = true;
        let _ = state.apply_meta_result(g, Ok(meta.clone()));
        let _ = state.apply_raw_result(g, etag, Ok((etag.to_string(), b"secret token".to_vec())));
        let e1 = state.find_epoch;
        assert_eq!(
            state.apply_find_query(e1, "secret".to_string()),
            (true, Some(0))
        );

        let _ = state.apply_raw_result(
            g,
            etag,
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "conflict".to_string(),
            }),
        );
        assert!(state.find_query.is_empty());
        assert_eq!(state.find_match_idx, 0);
        assert_ne!(state.find_epoch, e1);
        assert_eq!(
            state.apply_find_query(e1, "secret".to_string()),
            (false, None)
        );

        let g2 = state.begin_open("p1".to_string(), "a.txt".to_string());
        let _ = state.apply_meta_result(g2, Ok(meta.clone()));
        let _ = state.apply_raw_result(g2, etag, Ok((etag.to_string(), b"secret token".to_vec())));
        let e2 = state.find_epoch;
        assert_eq!(
            state.apply_find_query(e2, "secret".to_string()),
            (true, Some(0))
        );
        state.wipe_on_revocation();
        assert!(state.find_query.is_empty());
        assert_eq!(state.find_match_idx, 0);
        assert_ne!(state.find_epoch, e2);

        let g3 = state.begin_open("p1".to_string(), "a.txt".to_string());
        let _ = state.apply_meta_result(g3, Ok(meta));
        let _ = state.apply_raw_result(g3, etag, Ok((etag.to_string(), b"secret token".to_vec())));
        let e3 = state.find_epoch;
        assert_eq!(
            state.apply_find_query(e3, "secret".to_string()),
            (true, Some(0))
        );
        state.close();
        assert!(state.find_query.is_empty());
        assert_eq!(state.find_match_idx, 0);
        assert_ne!(state.find_epoch, e3);
    }
}
