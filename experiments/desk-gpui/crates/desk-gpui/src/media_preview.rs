use crate::theme::dim;
use crate::ui_components::{
    render_fill_column_clip, render_fill_row, render_fill_row_clip, render_row_between_clamped,
    render_truncated_ui_title, render_ui_title_semibold,
};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, Bounds, Div, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Pixels, RenderImage, Stateful, Styled, StyledImage, div, img,
    prelude::*, px, rgb, rgba,
};
use image::{DynamicImage, Frame, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};

use crate::icons::{IconName, icon_svg};
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, panel_border, radius, space, type_scale};

pub const MAX_LOCAL_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_IMAGE_DIMENSION: u32 = 8192;
pub const MAX_DECODE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_CACHED_IMAGES: usize = 32;
pub const MAX_CACHED_DECODED_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_CACHED_THUMBNAILS: usize = 256;
pub const MAX_CACHED_THUMBNAIL_BYTES: usize = 64 * 1024 * 1024;
pub const INLINE_THUMB_CARD_WIDTH_PX: f32 = dim::legacy::D196;
pub const INLINE_THUMB_STAGE_HEIGHT_PX: f32 = dim::legacy::D124;
pub const INLINE_THUMB_PIXEL_SCALE: f32 = 2.0;
pub const IMAGE_PREVIEW_PANE_WIDTH_PX: f32 = 440.0;
pub const MIN_CHAT_COLUMN_WIDTH_PX: f32 = 320.0;
pub const MIN_RIGHT_DRAWER_SIDE_WIDTH_PX: f32 = 260.0;
pub const LIVE_SURFACE_DEFAULT_WIDTH_PX: f32 = IMAGE_PREVIEW_PANE_WIDTH_PX;
pub const LIVE_SURFACE_MIN_WIDTH_PX: f32 = MIN_RIGHT_DRAWER_SIDE_WIDTH_PX;
pub const LIVE_SURFACE_MAX_WIDTH_PX: f32 = dim::legacy::D760;
pub const LIVE_SURFACE_RESIZE_STEP_PX: f32 = space::S6U;
pub const COMPACT_RIGHT_DRAWER_HEIGHT_RATIO: f32 = 0.38;

const FAILED_ENTRY_TTL: Duration = Duration::from_secs(5);
const TRANSPARENT_PIXEL_COLOR_WEIGHT: f32 = 1.0 / 256.0;
const ALLOWED_IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];
const SENSITIVE_DIR_NAMES: [&str; 12] = [
    ".ssh",
    ".gnupg",
    ".aws",
    ".codex",
    ".claude",
    ".gemini",
    ".agentflow-desk",
    ".kube",
    ".docker",
    ".netrc",
    "keychains",
    "private-keys-v1.d",
];
const FORBIDDEN_SYSTEM_PREFIXES: [&str; 5] = ["/etc", "/private/etc", "/proc", "/sys", "/dev"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatImageRef {
    pub label: String,
    pub raw_target: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLoopbackUrlRef {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatMediaRefs {
    pub images: Vec<ChatImageRef>,
    pub loopback_urls: Vec<ChatLoopbackUrlRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageLoadError {
    ForbiddenPath,
    UnsupportedExtension,
    Missing,
    NotRegularFile,
    TooLarge,
    DecodeFailed,
}

impl ImageLoadError {
    pub fn user_message(self) -> &'static str {
        match self {
            Self::ForbiddenPath => "보안 정책으로 열 수 없는 경로예요",
            Self::UnsupportedExtension => "지원하지 않는 이미지 형식이에요",
            Self::Missing => "이미지 파일을 찾을 수 없어요",
            Self::NotRegularFile => "일반 이미지 파일만 미리볼 수 있어요",
            Self::TooLarge => "이미지 크기가 20 MiB 제한을 넘었어요",
            Self::DecodeFailed => "이미지를 읽을 수 없어요",
        }
    }

    fn is_permanent(self) -> bool {
        matches!(self, Self::ForbiddenPath | Self::UnsupportedExtension)
    }
}

#[derive(Debug, Clone)]
pub struct DecodedLocalImage {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub file_bytes: u64,
    pub decoded_bytes: usize,
    pub canonical_path: PathBuf,
}

#[derive(Debug, Clone)]
enum CacheEntryValue {
    Loaded(DecodedLocalImage),
    Failed {
        error: ImageLoadError,
        cached_at: Instant,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    ino: u64,
}

fn read_file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some(FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
        #[cfg(unix)]
        ino: std::os::unix::fs::MetadataExt::ino(&meta),
    })
}

fn read_validated_file_stamp(path: &Path) -> Option<FileStamp> {
    if !path.is_absolute()
        || has_forbidden_path_component(path)
        || !is_supported_image_extension(path)
    {
        return None;
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    if has_forbidden_path_component(&canonical) || !is_supported_image_extension(&canonical) {
        return None;
    }
    read_file_stamp(&canonical)
}

#[derive(Debug, Clone)]
struct CacheEntry {
    value: CacheEntryValue,
    stamp: Option<FileStamp>,
    last_used_tick: u64,
    decoded_bytes: usize,
}

#[derive(Debug)]
pub struct LocalImageCache {
    entries: HashMap<PathBuf, CacheEntry>,
    max_entries: usize,
    max_decoded_bytes: usize,
    total_decoded_bytes: usize,
    tick: u64,
    disk_loads: u64,
    thumbnails: bool,
}

impl Default for LocalImageCache {
    fn default() -> Self {
        Self::new(MAX_CACHED_IMAGES, MAX_CACHED_DECODED_BYTES)
    }
}

impl LocalImageCache {
    pub fn new(max_entries: usize, max_decoded_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            max_entries: max_entries.max(1),
            max_decoded_bytes: max_decoded_bytes.max(4096),
            total_decoded_bytes: 0,
            tick: 0,
            disk_loads: 0,
            thumbnails: false,
        }
    }

    pub fn for_thumbnails() -> Self {
        Self {
            thumbnails: true,
            ..Self::new(MAX_CACHED_THUMBNAILS, MAX_CACHED_THUMBNAIL_BYTES)
        }
    }

    pub fn load_or_get(&mut self, path: &Path) -> Result<DecodedLocalImage, ImageLoadError> {
        let now = Instant::now();
        if !path.is_absolute() || has_forbidden_path_component(path) {
            return Err(ImageLoadError::ForbiddenPath);
        }
        if !is_supported_image_extension(path) {
            return Err(ImageLoadError::UnsupportedExtension);
        }
        if let Some(entry) = self.entries.get_mut(path) {
            match &entry.value {
                CacheEntryValue::Loaded(decoded) => {
                    let current_stamp = read_validated_file_stamp(path);
                    if current_stamp.is_some() && entry.stamp == current_stamp {
                        self.tick += 1;
                        entry.last_used_tick = self.tick;
                        return Ok(decoded.clone());
                    }
                }
                CacheEntryValue::Failed { error, cached_at } => {
                    if error.is_permanent() {
                        self.tick += 1;
                        entry.last_used_tick = self.tick;
                        return Err(*error);
                    }
                    let current_stamp = read_validated_file_stamp(path);
                    if now.duration_since(*cached_at) < FAILED_ENTRY_TTL
                        && entry.stamp == current_stamp
                    {
                        self.tick += 1;
                        entry.last_used_tick = self.tick;
                        return Err(*error);
                    }
                }
            }
        }

        self.disk_loads += 1;
        let (stamp, result) = match validate_local_image_path(path) {
            Ok((canonical, _)) => {
                let stamp = read_file_stamp(&canonical);
                let result = decode_validated_local_image(&canonical, self.thumbnails);
                (stamp, result)
            }
            Err(
                err @ (ImageLoadError::TooLarge
                | ImageLoadError::NotRegularFile
                | ImageLoadError::DecodeFailed),
            ) => (read_validated_file_stamp(path), Err(err)),
            Err(err) => (None, Err(err)),
        };
        self.insert_result(path.to_path_buf(), &result, stamp, now);
        result
    }

    #[cfg(test)]
    pub fn disk_load_count(&self) -> u64 {
        self.disk_loads
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    fn insert_result(
        &mut self,
        key: PathBuf,
        result: &Result<DecodedLocalImage, ImageLoadError>,
        stamp: Option<FileStamp>,
        now: Instant,
    ) {
        if let Some(previous) = self.entries.remove(&key) {
            self.total_decoded_bytes = self
                .total_decoded_bytes
                .saturating_sub(previous.decoded_bytes);
        }

        self.tick += 1;
        let (value, decoded_bytes) = match result {
            Ok(decoded) => (
                CacheEntryValue::Loaded(decoded.clone()),
                decoded.decoded_bytes,
            ),
            Err(error) => (
                CacheEntryValue::Failed {
                    error: *error,
                    cached_at: now,
                },
                0,
            ),
        };

        self.total_decoded_bytes = self.total_decoded_bytes.saturating_add(decoded_bytes);
        self.entries.insert(
            key,
            CacheEntry {
                value,
                stamp,
                last_used_tick: self.tick,
                decoded_bytes,
            },
        );
        self.evict_if_needed();
    }

    fn evict_if_needed(&mut self) {
        while self.entries.len() > self.max_entries
            || (self.entries.len() > 1 && self.total_decoded_bytes > self.max_decoded_bytes)
        {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_tick)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                self.total_decoded_bytes = self
                    .total_decoded_bytes
                    .saturating_sub(removed.decoded_bytes);
            }
        }
    }
}

fn shared_local_image_cache() -> &'static Mutex<LocalImageCache> {
    static CACHE: OnceLock<Mutex<LocalImageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LocalImageCache::default()))
}

pub fn load_cached_local_image(path: &Path) -> Result<DecodedLocalImage, ImageLoadError> {
    let mut cache = shared_local_image_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.load_or_get(path)
}

fn shared_thumbnail_cache() -> &'static Mutex<LocalImageCache> {
    static CACHE: OnceLock<Mutex<LocalImageCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LocalImageCache::for_thumbnails()))
}

fn load_cached_thumbnail(path: &Path) -> Result<DecodedLocalImage, ImageLoadError> {
    let mut cache = shared_thumbnail_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache.load_or_get(path)
}

pub fn is_supported_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ALLOWED_IMAGE_EXTENSIONS
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
}

fn has_forbidden_path_component(path: &Path) -> bool {
    let path_str = path.to_string_lossy();
    if path_str.contains('\0') {
        return true;
    }
    for prefix in FORBIDDEN_SYSTEM_PREFIXES {
        if path_str == prefix || path_str.starts_with(&format!("{prefix}/")) {
            return true;
        }
    }
    let components: Vec<Component<'_>> = path.components().collect();
    for (ix, component) in components.iter().enumerate() {
        match component {
            Component::ParentDir => return true,
            Component::Normal(name) => {
                let text = name.to_string_lossy();
                let is_allowed_chat_attachments_root = text.eq_ignore_ascii_case(".agentflow-desk")
                    && matches!(
                        components.get(ix + 1),
                        Some(Component::Normal(next))
                            if next.to_string_lossy().eq_ignore_ascii_case("chat-attachments")
                    );
                if is_allowed_chat_attachments_root {
                    continue;
                }
                if text.starts_with('.') {
                    return true;
                }
                if SENSITIVE_DIR_NAMES
                    .iter()
                    .any(|denied| text.eq_ignore_ascii_case(denied))
                {
                    return true;
                }
            }
            Component::RootDir | Component::Prefix(_) | Component::CurDir => {}
        }
    }
    false
}

pub fn validate_local_image_path(path: &Path) -> Result<(PathBuf, u64), ImageLoadError> {
    if !path.is_absolute() {
        return Err(ImageLoadError::ForbiddenPath);
    }
    if has_forbidden_path_component(path) {
        return Err(ImageLoadError::ForbiddenPath);
    }
    if !is_supported_image_extension(path) {
        return Err(ImageLoadError::UnsupportedExtension);
    }

    let canonical = match std::fs::canonicalize(path) {
        Ok(resolved) => resolved,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(ImageLoadError::Missing);
        }
        Err(_) => return Err(ImageLoadError::ForbiddenPath),
    };

    if has_forbidden_path_component(&canonical) {
        return Err(ImageLoadError::ForbiddenPath);
    }
    if !is_supported_image_extension(&canonical) {
        return Err(ImageLoadError::UnsupportedExtension);
    }

    let meta = std::fs::symlink_metadata(&canonical).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ImageLoadError::Missing
        } else {
            ImageLoadError::ForbiddenPath
        }
    })?;
    if !meta.file_type().is_file() {
        return Err(ImageLoadError::NotRegularFile);
    }
    let file_len = meta.len();
    if file_len == 0 {
        return Err(ImageLoadError::DecodeFailed);
    }
    if file_len > MAX_LOCAL_IMAGE_BYTES {
        return Err(ImageLoadError::TooLarge);
    }
    Ok((canonical, file_len))
}

fn image_format_from_extension(path: &Path) -> Option<ImageFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::WebP),
        "gif" => Some(ImageFormat::Gif),
        _ => None,
    }
}

fn area_weights(source: u32, target: u32) -> Vec<Vec<(usize, f32)>> {
    let ratio = source as f32 / target as f32;
    (0..target)
        .map(|ix| {
            let start = ix as f32 * ratio;
            let end = (start + ratio).min(source as f32);
            (start as u32..end.ceil() as u32)
                .map(|pixel| {
                    let covered = end.min((pixel + 1) as f32) - start.max(pixel as f32);
                    (pixel as usize, covered / ratio)
                })
                .collect()
        })
        .collect()
}

fn average_areas<const CHANNELS: usize>(
    source: &[u8],
    (width, height): (u32, u32),
    (target_width, target_height): (u32, u32),
) -> RgbaImage {
    const OPAQUE: f32 = u8::MAX as f32;
    const ALPHA_CHECK_PIXELS: usize = 64;
    let alpha_of = |pixel: &[u8; CHANNELS]| pixel.get(3).copied().unwrap_or(u8::MAX);
    let color_weight = |alpha: f32| {
        (alpha + TRANSPARENT_PIXEL_COLOR_WEIGHT) / (OPAQUE + TRANSPARENT_PIXEL_COLOR_WEIGHT)
    };
    let columns = area_weights(width, target_width);
    let rows = area_weights(height, target_height);
    let row_bytes = width as usize * CHANNELS;
    let mut line = vec![[0.0f32; CHANNELS]; width as usize];
    let mut averaged = RgbaImage::new(target_width, target_height);

    for (row, target_row) in rows.iter().zip(averaged.rows_mut()) {
        line.fill([0.0; CHANNELS]);
        for &(source_y, covered) in row {
            let source_row = &source[source_y * row_bytes..][..row_bytes];
            let source_pixels = source_row.as_chunks::<CHANNELS>().0;
            for (sums, pixels) in line
                .chunks_mut(ALPHA_CHECK_PIXELS)
                .zip(source_pixels.chunks(ALPHA_CHECK_PIXELS))
            {
                let lowest_alpha = pixels
                    .iter()
                    .fold(u8::MAX, |lowest, pixel| lowest.min(alpha_of(pixel)));
                if lowest_alpha == u8::MAX {
                    let values = pixels.as_flattened();
                    for (sum, value) in sums.as_flattened_mut().iter_mut().zip(values) {
                        *sum += covered * f32::from(*value);
                    }
                    continue;
                }
                for (sum, pixel) in sums.iter_mut().zip(pixels) {
                    let alpha = f32::from(alpha_of(pixel));
                    let weight = covered * color_weight(alpha);
                    sum[0] += weight * f32::from(pixel[0]);
                    sum[1] += weight * f32::from(pixel[1]);
                    sum[2] += weight * f32::from(pixel[2]);
                    sum[CHANNELS - 1] += covered * alpha;
                }
            }
        }
        for (column, target_pixel) in columns.iter().zip(target_row) {
            let mut sum = [0.0f32; CHANNELS];
            for &(source_x, covered) in column {
                for (total, value) in sum.iter_mut().zip(line[source_x]) {
                    *total += covered * value;
                }
            }
            let alpha = sum.get(3).copied().unwrap_or(OPAQUE);
            let [red, green, blue] =
                [sum[0], sum[1], sum[2]].map(|value| (value / color_weight(alpha)).round() as u8);
            *target_pixel = Rgba([red, green, blue, alpha.round() as u8]);
        }
    }
    averaged
}

fn shrink_to_inline_card(decoded: DynamicImage) -> RgbaImage {
    let scale = (INLINE_THUMB_CARD_WIDTH_PX * INLINE_THUMB_PIXEL_SCALE / decoded.width() as f32)
        .min(INLINE_THUMB_STAGE_HEIGHT_PX * INLINE_THUMB_PIXEL_SCALE / decoded.height() as f32);
    shrink_by(decoded, scale)
}

pub(crate) fn shrink_by(decoded: DynamicImage, scale: f32) -> RgbaImage {
    let (width, height) = (decoded.width(), decoded.height());
    if scale >= 1.0 {
        return decoded.into_rgba8();
    }
    let source_size = (width, height);
    let target_size = (
        ((width as f32 * scale).round() as u32).max(1),
        ((height as f32 * scale).round() as u32).max(1),
    );
    match decoded {
        DynamicImage::ImageRgb8(pixels) => {
            average_areas::<3>(pixels.as_raw(), source_size, target_size)
        }
        other => average_areas::<4>(other.into_rgba8().as_raw(), source_size, target_size),
    }
}

fn decode_validated_local_image(
    canonical: &Path,
    thumbnail: bool,
) -> Result<DecodedLocalImage, ImageLoadError> {
    let file = File::open(canonical).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            ImageLoadError::Missing
        } else {
            ImageLoadError::ForbiddenPath
        }
    })?;
    let mut bytes = Vec::new();
    let mut limited = file.take(MAX_LOCAL_IMAGE_BYTES + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|_| ImageLoadError::DecodeFailed)?;
    if bytes.is_empty() {
        return Err(ImageLoadError::DecodeFailed);
    }
    if bytes.len() as u64 > MAX_LOCAL_IMAGE_BYTES {
        return Err(ImageLoadError::TooLarge);
    }
    let file_bytes = bytes.len() as u64;

    let mut reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| ImageLoadError::DecodeFailed)?;
    if reader.format().is_none() {
        if let Some(ext_format) = image_format_from_extension(canonical) {
            reader.set_format(ext_format);
        } else {
            return Err(ImageLoadError::UnsupportedExtension);
        }
    }
    let format = reader
        .format()
        .ok_or(ImageLoadError::UnsupportedExtension)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Gif
    ) {
        return Err(ImageLoadError::UnsupportedExtension);
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    reader.limits(limits);

    let decoded = reader.decode().map_err(|_| ImageLoadError::DecodeFailed)?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err(ImageLoadError::DecodeFailed);
    }
    let mut pixels = if thumbnail {
        shrink_to_inline_card(decoded)
    } else {
        decoded.into_rgba8()
    };
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let decoded_bytes = pixels.as_raw().len();
    let render_image = Arc::new(RenderImage::new([Frame::new(pixels)]));

    Ok(DecodedLocalImage {
        image: render_image,
        width,
        height,
        file_bytes,
        decoded_bytes,
        canonical_path: canonical.to_path_buf(),
    })
}

pub fn is_allowed_loopback_preview_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let rest = if let Some(after) = trimmed.strip_prefix("http://127.0.0.1:") {
        after
    } else if let Some(after) = trimmed.strip_prefix("http://localhost:") {
        after
    } else {
        return false;
    };
    let authority_tail = match rest.find(['/', '?', '#']) {
        Some(idx) => &rest[..idx],
        None => rest,
    };
    if authority_tail.is_empty() || !authority_tail.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(authority_tail.parse::<u16>(), Ok(port) if port > 0)
}

fn percent_decode_path(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0usize;
    while ix < bytes.len() {
        if bytes[ix] == b'%' && ix + 2 < bytes.len() {
            let hi = (bytes[ix + 1] as char).to_digit(16);
            let lo = (bytes[ix + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                let decoded = ((h << 4) | l) as u8;
                if decoded == 0 {
                    return None;
                }
                out.push(decoded);
                ix += 3;
                continue;
            }
        }
        if bytes[ix] == 0 {
            return None;
        }
        out.push(bytes[ix]);
        ix += 1;
    }
    String::from_utf8(out).ok()
}

fn strip_markdown_destination(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('<')
        && let Some(end) = rest.find('>')
    {
        return rest[..end].trim();
    }
    for quote in [" \"", " '", "\t\"", "\t'"] {
        if let Some(pos) = trimmed.find(quote) {
            return trimmed[..pos].trim();
        }
    }
    trimmed
}

fn resolve_local_image_target(raw_target: &str) -> Option<PathBuf> {
    let dest = strip_markdown_destination(raw_target);
    if dest.is_empty() {
        return None;
    }
    let path_str = if let Some(rest) = dest.strip_prefix("file://localhost/") {
        let without_query = rest.split(['?', '#']).next().unwrap_or(rest);
        let decoded = percent_decode_path(without_query)?;
        format!("/{decoded}")
    } else if let Some(rest) = dest.strip_prefix("file:///") {
        let without_query = rest.split(['?', '#']).next().unwrap_or(rest);
        let decoded = percent_decode_path(without_query)?;
        format!("/{decoded}")
    } else if dest.starts_with('/') {
        let without_query = dest.split(['?', '#']).next().unwrap_or(dest);
        if without_query.contains('\0') {
            return None;
        }
        without_query.to_string()
    } else {
        return None;
    };

    let path = PathBuf::from(path_str);
    if !path.is_absolute() || !is_supported_image_extension(&path) {
        return None;
    }
    Some(path)
}

fn default_label_for_path(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| "이미지".to_string())
}

fn strip_fenced_code_blocks(markdown: &str) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut in_fence = false;
    let mut fence_marker: Option<&str> = None;

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if !in_fence {
            if trimmed.starts_with("```") {
                in_fence = true;
                fence_marker = Some("```");
                continue;
            }
            if trimmed.starts_with("~~~") {
                in_fence = true;
                fence_marker = Some("~~~");
                continue;
            }
            out.push_str(line);
            out.push('\n');
        } else if let Some(marker) = fence_marker
            && trimmed.starts_with(marker)
            && trimmed[marker.len()..].trim().is_empty()
        {
            in_fence = false;
            fence_marker = None;
        }
    }
    out
}

fn find_closing_bracket(text: &str, open_ix: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (rel, ch) in text[open_ix..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_ix + rel);
                }
            }
            '\n' => return None,
            _ => {}
        }
    }
    None
}

fn find_closing_paren(text: &str, open_ix: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut escaped = false;
    for (rel, ch) in text[open_ix..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(open_ix + rel);
                }
            }
            '\n' => return None,
            _ => {}
        }
    }
    None
}

fn trim_bare_url_trailing(raw: &str) -> &str {
    let mut end = raw.len();
    while end > 0 {
        let ch = raw[..end].chars().next_back().unwrap_or(' ');
        if matches!(
            ch,
            '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '>' | '"' | '\'' | '`'
        ) {
            end -= ch.len_utf8();
        } else {
            break;
        }
    }
    &raw[..end]
}

fn extract_bare_loopback_urls(
    prose: &str,
    seen_urls: &mut HashSet<String>,
    out: &mut Vec<ChatLoopbackUrlRef>,
) {
    for prefix in ["http://127.0.0.1:", "http://localhost:"] {
        let mut cursor = 0usize;
        while let Some(rel) = prose[cursor..].find(prefix) {
            let start = cursor + rel;
            let rest = &prose[start..];
            let raw_end = rest
                .char_indices()
                .find(|(_, ch)| {
                    ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | '`' | ')' | ']')
                })
                .map(|(ix, _)| ix)
                .unwrap_or(rest.len());
            let candidate = trim_bare_url_trailing(&rest[..raw_end]);
            if is_allowed_loopback_preview_url(candidate) && seen_urls.insert(candidate.to_string())
            {
                out.push(ChatLoopbackUrlRef {
                    label: candidate.to_string(),
                    url: candidate.to_string(),
                });
            }
            cursor = start + prefix.len().max(raw_end);
        }
    }
}

pub fn extract_chat_media_references(markdown: &str) -> ChatMediaRefs {
    let prose = strip_fenced_code_blocks(markdown);
    let mut images = Vec::new();
    let mut loopback_urls = Vec::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut seen_urls: HashSet<String> = HashSet::new();

    let mut ix = 0usize;
    while ix < prose.len() {
        let rest = &prose[ix..];
        let (is_image, bracket_open) = if rest.starts_with("![") {
            (true, ix + 1)
        } else if rest.starts_with('[') {
            (false, ix)
        } else {
            let step = rest.chars().next().map(char::len_utf8).unwrap_or(1);
            ix += step;
            continue;
        };

        let Some(bracket_close) = find_closing_bracket(&prose, bracket_open) else {
            ix = bracket_open + 1;
            continue;
        };
        let paren_open = bracket_close + 1;
        if prose.as_bytes().get(paren_open) != Some(&b'(') {
            ix = bracket_close + 1;
            continue;
        }
        let Some(paren_close) = find_closing_paren(&prose, paren_open) else {
            ix = paren_open + 1;
            continue;
        };

        let raw_label = prose[bracket_open + 1..bracket_close].trim();
        let raw_target = prose[paren_open + 1..paren_close].trim();
        let dest = strip_markdown_destination(raw_target);

        if let Some(path) = resolve_local_image_target(raw_target) {
            if seen_paths.insert(path.clone()) {
                let label = if raw_label.is_empty() {
                    default_label_for_path(&path)
                } else {
                    raw_label.to_string()
                };
                images.push(ChatImageRef {
                    label,
                    raw_target: dest.to_string(),
                    path,
                });
            }
        } else if !is_image
            && is_allowed_loopback_preview_url(dest)
            && seen_urls.insert(dest.to_string())
        {
            let label = if raw_label.is_empty() {
                dest.to_string()
            } else {
                raw_label.to_string()
            };
            loopback_urls.push(ChatLoopbackUrlRef {
                label,
                url: dest.to_string(),
            });
        }

        ix = paren_close + 1;
    }

    extract_bare_loopback_urls(&prose, &mut seen_urls, &mut loopback_urls);

    ChatMediaRefs {
        images,
        loopback_urls,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImagePreviewGallery {
    pub items: Vec<ChatImageRef>,
    pub active_index: usize,
}

impl ImagePreviewGallery {
    pub fn new(items: Vec<ChatImageRef>, active_index: usize) -> Option<Self> {
        if items.is_empty() {
            return None;
        }
        let clamped = active_index.min(items.len() - 1);
        Some(Self {
            items,
            active_index: clamped,
        })
    }

    pub fn active_item(&self) -> Option<&ChatImageRef> {
        self.items.get(self.active_index)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn prev(&mut self) {
        if self.items.len() <= 1 {
            return;
        }
        self.active_index = (self.active_index + self.items.len() - 1) % self.items.len();
    }

    pub fn next(&mut self) {
        if self.items.len() <= 1 {
            return;
        }
        self.active_index = (self.active_index + 1) % self.items.len();
    }

    pub fn select(&mut self, index: usize) {
        if self.items.is_empty() {
            return;
        }
        self.active_index = index.min(self.items.len() - 1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RightDrawerLayout {
    Side { width_px: f32 },
    Stacked { height_ratio: f32 },
}

pub fn available_workspace_width(viewport_width: f32, sidebar_width: f32) -> f32 {
    (viewport_width - sidebar_width).max(0.0)
}

pub fn can_show_live_surface_with_side_thread(viewport_width: f32, viewport_height: f32) -> bool {
    viewport_width.is_finite()
        && viewport_height.is_finite()
        && viewport_height >= crate::theme::nara_layout::NARA_COMPACT_MIN_HEIGHT_PX
        && viewport_width
            >= MIN_CHAT_COLUMN_WIDTH_PX
                + LIVE_SURFACE_MIN_WIDTH_PX
                + crate::theme::nara_layout::thread_dock_width_px(viewport_width)
}

pub fn should_auto_collapse_sidebar_for_live_surface(
    viewport_width: f32,
    sidebar_width: f32,
    overview_width: f32,
    mirror_preferred_width: f32,
) -> bool {
    if !viewport_width.is_finite()
        || !sidebar_width.is_finite()
        || !overview_width.is_finite()
        || !mirror_preferred_width.is_finite()
        || sidebar_width <= 0.0
    {
        return false;
    }
    let safe_overview = overview_width.max(0.0);
    let target_mirror =
        mirror_preferred_width.clamp(LIVE_SURFACE_MIN_WIDTH_PX, LIVE_SURFACE_MAX_WIDTH_PX);
    viewport_width - sidebar_width - safe_overview < MIN_CHAT_COLUMN_WIDTH_PX + target_mirror
}

pub fn live_surface_effective_sidebar_width(
    viewport_width: f32,
    base_sidebar_width: f32,
    overview_width: f32,
    mirror_preferred_width: f32,
) -> f32 {
    if should_auto_collapse_sidebar_for_live_surface(
        viewport_width,
        base_sidebar_width,
        overview_width,
        mirror_preferred_width,
    ) {
        0.0
    } else {
        base_sidebar_width
    }
}

pub fn max_side_right_drawer_width(available_width: f32, max_width: f32) -> f32 {
    if !available_width.is_finite() {
        return max_width;
    }
    let by_chat = (available_width - MIN_CHAT_COLUMN_WIDTH_PX).max(0.0);
    max_width.min(by_chat)
}

pub fn clamp_right_drawer_width(
    available_width: f32,
    preferred_width: f32,
    min_width: f32,
    max_width: f32,
) -> f32 {
    let base = if preferred_width.is_finite() {
        preferred_width
    } else {
        min_width
    };
    let effective_max = max_side_right_drawer_width(available_width, max_width);
    if effective_max < min_width {
        return effective_max;
    }
    base.clamp(min_width, effective_max)
}

pub fn step_right_drawer_width(
    current_width: f32,
    delta_px: f32,
    available_width: f32,
    min_width: f32,
    max_width: f32,
) -> f32 {
    let base = if current_width.is_finite() {
        current_width
    } else {
        min_width
    };
    let step = if delta_px.is_finite() { delta_px } else { 0.0 };
    clamp_right_drawer_width(available_width, base + step, min_width, max_width)
}

pub fn resolve_resizable_right_drawer_layout(
    available_width: f32,
    preferred_width: f32,
    min_width: f32,
    max_width: f32,
) -> RightDrawerLayout {
    let clamped = clamp_right_drawer_width(available_width, preferred_width, min_width, max_width);
    if clamped < min_width {
        RightDrawerLayout::Stacked {
            height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
        }
    } else {
        RightDrawerLayout::Side { width_px: clamped }
    }
}

pub fn resolve_right_drawer_layout(
    available_width: f32,
    preferred_width: f32,
) -> RightDrawerLayout {
    let max_drawer_width = available_width - MIN_CHAT_COLUMN_WIDTH_PX;
    let clamped = preferred_width.min(max_drawer_width);
    if clamped < MIN_RIGHT_DRAWER_SIDE_WIDTH_PX {
        RightDrawerLayout::Stacked {
            height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
        }
    } else {
        RightDrawerLayout::Side { width_px: clamped }
    }
}

pub fn right_drawer_container(
    center: Div,
    drawer_slot: AnyElement,
    layout: RightDrawerLayout,
) -> Div {
    match layout {
        RightDrawerLayout::Side { .. } => render_fill_row_clip().child(center).child(drawer_slot),
        RightDrawerLayout::Stacked { .. } => render_fill_column_clip()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(center),
            )
            .child(drawer_slot),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveRightPanel {
    None,
    DiffOrBrowser,
    ImagePreview,
    LiveSurface,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RightPanelSlotState {
    pub diff_open: bool,
    pub browser_in_bots: bool,
    pub image_preview: Option<ImagePreviewGallery>,
    pub live_surface_open: bool,
}

impl RightPanelSlotState {
    pub fn new(initial_diff_open: bool) -> Self {
        Self {
            diff_open: initial_diff_open,
            browser_in_bots: false,
            image_preview: None,
            live_surface_open: false,
        }
    }

    pub fn open_live_surface(&mut self) {
        self.image_preview = None;
        self.diff_open = false;
        self.browser_in_bots = false;
        self.live_surface_open = true;
    }

    pub fn close_live_surface(&mut self) {
        self.live_surface_open = false;
    }

    pub fn open_image_preview(&mut self, items: Vec<ChatImageRef>, active_index: usize) -> bool {
        let Some(gallery) = ImagePreviewGallery::new(items, active_index) else {
            return false;
        };
        self.live_surface_open = false;
        self.image_preview = Some(gallery);
        true
    }

    pub fn close_image_preview(&mut self) {
        self.image_preview = None;
    }

    pub fn prev_image(&mut self) {
        if let Some(gallery) = &mut self.image_preview {
            gallery.prev();
        }
    }

    pub fn next_image(&mut self) {
        if let Some(gallery) = &mut self.image_preview {
            gallery.next();
        }
    }

    pub fn select_image(&mut self, index: usize) {
        if let Some(gallery) = &mut self.image_preview {
            gallery.select(index);
        }
    }

    pub fn open_qa_browser(&mut self, in_bots: bool) {
        self.image_preview = None;
        self.live_surface_open = false;
        self.diff_open = true;
        if in_bots {
            self.browser_in_bots = true;
        }
    }

    pub fn close_bots_browser(&mut self) {
        self.browser_in_bots = false;
        self.diff_open = false;
    }

    pub fn toggle_diff_pane(&mut self) -> bool {
        if self.image_preview.is_some() || self.live_surface_open {
            self.image_preview = None;
            self.live_surface_open = false;
            self.diff_open = true;
            return true;
        }
        self.diff_open = !self.diff_open;
        if !self.diff_open {
            self.browser_in_bots = false;
        }
        self.diff_open
    }

    pub fn set_diff_open(&mut self, open: bool) {
        self.diff_open = open;
        if open {
            self.live_surface_open = false;
        } else {
            self.browser_in_bots = false;
        }
    }

    pub fn resolve_active_panel(
        &self,
        is_chat_workspace: bool,
        is_bots_view: bool,
    ) -> ActiveRightPanel {
        if self.image_preview.is_some() && (is_chat_workspace || is_bots_view) {
            return ActiveRightPanel::ImagePreview;
        }
        if self.live_surface_open && is_chat_workspace {
            return ActiveRightPanel::LiveSurface;
        }
        if self.diff_open && (is_chat_workspace || (is_bots_view && self.browser_in_bots)) {
            return ActiveRightPanel::DiffOrBrowser;
        }
        ActiveRightPanel::None
    }
}

pub type OpenImagePreviewHandler = Arc<dyn Fn(Vec<ChatImageRef>, usize) + Send + Sync>;
pub type OpenLoopbackUrlHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type MediaGalleryBoundsObserver = Rc<dyn Fn(Vec<Bounds<Pixels>>)>;

pub fn format_file_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.0} KiB", bytes as f64 / KIB as f64)
    } else {
        format!("{bytes} B")
    }
}

pub fn render_chat_image_gallery(
    id_prefix: &'static str,
    message_ix: usize,
    images: &[ChatImageRef],
    palette: &'static ThemePalette,
    on_open: Option<OpenImagePreviewHandler>,
) -> AnyElement {
    render_chat_image_gallery_observed(id_prefix, message_ix, images, palette, on_open, None)
}

pub fn render_chat_image_gallery_observed(
    id_prefix: &'static str,
    message_ix: usize,
    images: &[ChatImageRef],
    palette: &'static ThemePalette,
    on_open: Option<OpenImagePreviewHandler>,
    observer: Option<MediaGalleryBoundsObserver>,
) -> AnyElement {
    let mut strip = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_start()
        .gap(px(space::S2_5U));

    if let Some(obs) = observer {
        strip = strip.on_children_prepainted(move |children, _, _| {
            obs(children);
        });
    }

    let gallery_vec: Vec<ChatImageRef> = images.to_vec();

    for (img_ix, item) in images.iter().enumerate() {
        let card_id = (
            id_prefix,
            message_ix.saturating_mul(64).saturating_add(img_ix),
        );
        match load_cached_thumbnail(&item.path) {
            Ok(decoded) => {
                let mut card = div()
                    .id(card_id)
                    .flex_shrink_0()
                    .w(px(INLINE_THUMB_CARD_WIDTH_PX))
                    .max_w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.card_border))
                    .shadow(palette.lift_1())
                    .cursor_pointer()
                    .hover(|s| s.border_color(palette.active_border()).bg(rgb(palette.s2)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    });

                if let Some(handler) = on_open.clone() {
                    let gallery_for_click = gallery_vec.clone();
                    card = card.on_click(move |_, _, _| {
                        handler(gallery_for_click.clone(), img_ix);
                    });
                }

                let stage = div()
                    .w_full()
                    .h(px(INLINE_THUMB_STAGE_HEIGHT_PX))
                    .bg(rgb(palette.sunk))
                    .border_b_1()
                    .border_color(rgba(palette.border_subtle))
                    .p(px(space::S1_5U))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .child(
                        img(gpui::ImageSource::Render(decoded.image))
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Contain),
                    );

                let caption = div()
                    .w_full()
                    .min_w_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(render_truncated_ui_title(palette).child(item.label.clone()))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!("{}×{}", decoded.width, decoded.height)),
                            )
                            .child(
                                div()
                                    .min_w(px(space::legacy::PX60))
                                    .max_w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::legacy::PX3))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(icon_svg(
                                        IconName::Search,
                                        11.0,
                                        Hsla::from(rgb(palette.fg3)),
                                    ))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child("우측 패널에서 보기"),
                                    ),
                            ),
                    );

                strip = strip.child(card.child(stage).child(caption));
            }
            Err(err) => {
                let fallback = div()
                    .id(card_id)
                    .flex_shrink_0()
                    .w(px(INLINE_THUMB_CARD_WIDTH_PX))
                    .max_w_full()
                    .min_w_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(icon_svg(
                                IconName::Alert,
                                12.0,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child(item.label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .truncate()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(err.user_message()),
                    );

                strip = strip.child(fallback);
            }
        }
    }

    strip.into_any_element()
}

pub fn render_chat_loopback_links(
    id_prefix: &'static str,
    message_ix: usize,
    urls: &[ChatLoopbackUrlRef],
    palette: &'static ThemePalette,
    on_open: Option<OpenLoopbackUrlHandler>,
) -> AnyElement {
    let mut strip = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U));

    for (url_ix, item) in urls.iter().enumerate() {
        let chip_id = (
            id_prefix,
            message_ix.saturating_mul(32).saturating_add(url_ix),
        );
        let display_label = if item.label == item.url {
            item.url.clone()
        } else {
            format!("{} ({})", item.label, item.url)
        };
        let mut chip = div()
            .id(chip_id)
            .flex_shrink_0()
            .max_w_full()
            .px(px(space::S2_5U))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::PILL))
            .bg(palette.tint_bg(palette.running))
            .border_1()
            .border_color(palette.tint_border(palette.running))
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.running))
            .cursor_pointer()
            .hover(|s| s.border_color(rgb(palette.running)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(icon_svg(
                IconName::ExternalLink,
                12.0,
                Hsla::from(rgb(palette.running)),
            ))
            .child(
                div()
                    .min_w(px(space::legacy::PX60))
                    .max_w_full()
                    .truncate()
                    .child(display_label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .child("브라우저에서 보기"),
            );

        if let Some(handler) = on_open.clone() {
            let url_for_click = item.url.clone();
            chip = chip.on_click(move |_, _, _| {
                if is_allowed_loopback_preview_url(&url_for_click) {
                    handler(url_for_click.clone());
                }
            });
        }

        strip = strip.child(chip);
    }

    strip.into_any_element()
}

pub struct ImagePreviewPanelCallbacks {
    pub on_prev: Arc<dyn Fn() + Send + Sync>,
    pub on_next: Arc<dyn Fn() + Send + Sync>,
    pub on_select: Arc<dyn Fn(usize) + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

pub fn render_image_preview_panel(
    gallery: &ImagePreviewGallery,
    palette: &'static ThemePalette,
    callbacks: ImagePreviewPanelCallbacks,
) -> Stateful<Div> {
    render_image_preview_panel_observed(gallery, palette, callbacks, None)
}

pub fn render_image_preview_panel_observed(
    gallery: &ImagePreviewGallery,
    palette: &'static ThemePalette,
    callbacks: ImagePreviewPanelCallbacks,
    observer: Option<MediaGalleryBoundsObserver>,
) -> Stateful<Div> {
    let total = gallery.len();
    let active_ix = gallery.active_index;
    let active = gallery.active_item();

    let mut header_left = render_fill_row()
        .child(icon_svg(
            IconName::PanelRight,
            14.0,
            Hsla::from(rgb(palette.fg2)),
        ))
        .child(render_ui_title_semibold(palette).child("이미지 미리보기"));

    if total > 1 {
        header_left = header_left.child(
            div()
                .flex_shrink_0()
                .px(px(space::legacy::PX7))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(format!("{} / {}", active_ix + 1, total)),
        );
    }

    let mut header_controls = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S1U));
    if total > 1 {
        let on_prev = Arc::clone(&callbacks.on_prev);
        let on_next = Arc::clone(&callbacks.on_next);
        header_controls = header_controls
            .child(
                div()
                    .id("image-preview-prev")
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                    .on_click(move |_, _, _| on_prev())
                    .child("이전"),
            )
            .child(
                div()
                    .id("image-preview-next")
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                    .on_click(move |_, _, _| on_next())
                    .child("다음"),
            );
    }

    let on_close = Arc::clone(&callbacks.on_close);
    header_controls = header_controls.child(
        div()
            .id("image-preview-close")
            .size(px(space::legacy::PX26))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(palette.s3)))
            .on_click(move |_, _, _| on_close())
            .child(icon_svg(
                IconName::Close,
                13.0,
                Hsla::from(rgb(palette.fg2)),
            )),
    );

    let header = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(header_left)
        .child(header_controls);

    let loaded_active = active.map(|item| (item, load_cached_local_image(&item.path)));

    let stage_child: AnyElement = match &loaded_active {
        Some((_, Ok(decoded))) => div()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .p(px(space::S2_5U))
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .child(
                img(gpui::ImageSource::Render(decoded.image.clone()))
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element(),
        Some((item, Err(err))) => div()
            .w_full()
            .max_w(px(dim::legacy::D320))
            .p(px(space::S4U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::S2U))
            .child(icon_svg(
                IconName::Alert,
                22.0,
                Hsla::from(rgb(palette.needs)),
            ))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .text_center()
                    .child(item.label.clone()),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .text_center()
                    .child(err.user_message()),
            )
            .into_any_element(),
        None => div()
            .text_size(px(type_scale::UI))
            .text_color(rgb(palette.fg3))
            .child("표시할 이미지가 없어요.")
            .into_any_element(),
    };

    let stage = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .p(px(space::S3_5U))
        .bg(rgb(palette.sunk))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(stage_child);

    let mut footer = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .py(px(space::S3U))
        .border_t_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.s1))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));

    if let Some((item, result)) = &loaded_active {
        let filename = match result {
            Ok(decoded) => default_label_for_path(&decoded.canonical_path),
            Err(_) => default_label_for_path(&item.path),
        };
        let dims_label = match result {
            Ok(decoded) => format!(
                "{} × {} px · {}",
                decoded.width,
                decoded.height,
                format_file_size(decoded.file_bytes)
            ),
            Err(err) => err.user_message().to_string(),
        };

        footer = footer
            .child(render_truncated_ui_title(palette).child(item.label.clone()))
            .child(
                render_row_between_clamped()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(filename),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .child(dims_label),
                    ),
            );
    }

    if total > 1 {
        let mut picker_strip = div()
            .w_full()
            .min_w_0()
            .pt(px(space::S1U))
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (ix, item) in gallery.items.iter().enumerate() {
            let selected = ix == active_ix;
            let on_select = Arc::clone(&callbacks.on_select);
            picker_strip = picker_strip.child(
                div()
                    .id(("image-preview-pill", ix))
                    .flex_shrink_0()
                    .max_w(px(dim::legacy::D140))
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS3))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)).text_color(rgb(palette.fg)))
                    .on_click(move |_, _, _| on_select(ix))
                    .child(div().w_full().min_w_0().truncate().child(format!(
                        "{}. {}",
                        ix + 1,
                        item.label
                    ))),
            );
        }
        footer = footer.child(
            div()
                .id("image-preview-picker-scroll")
                .block()
                .w_full()
                .min_w_0()
                .max_h(px(dim::legacy::D88))
                .overflow_y_scroll()
                .child(picker_strip),
        );
    }

    div()
        .when_some(observer, |el, obs| {
            el.on_children_prepainted(move |children, _, _| obs(children))
        })
        .id("right-image-preview-panel")
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(palette.s1))
        .border_l_1()
        .border_color(panel_border(palette, false))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(stage)
        .child(footer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::{gif::GifEncoder, jpeg::JpegEncoder, png::PngEncoder},
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-media-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_tiny_png(path: &Path, width: u32, height: u32) {
        let pixels = vec![120u8; (width * height * 4) as usize];
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
            .expect("encode png");
        std::fs::write(path, out).expect("write png");
    }

    #[test]
    fn extracts_markdown_images_local_image_links_and_file_urls() {
        let md = "\
디자인 시안 5장을 정리했습니다:
1. [가상 기준안](/private/var/folders/ab/shot1.png)
2. ![다크 모드 대시보드](file:///private/var/folders/ab/My%20Shot%202.JPG)
3. [모바일 레이아웃](/private/var/folders/ab/shot3.webp \"mobile\")
4. ![애니메이션 확인](</private/var/folders/ab/shot 4.gif>)
5. [라이트 모드](file://localhost/private/var/folders/ab/shot5.jpeg)

참고 문서: [설계서](/private/var/folders/ab/design.md)
원격 이미지: ![remote](https://example.com/banner.png)
프리뷰 서버: [로컬 미리보기](http://127.0.0.1:5173/preview) 및 http://localhost:4317/bots
외부 사이트: [외부](https://example.com)

```markdown
![코드블록 내부는 무시](/private/var/folders/ab/ignored.png)
http://127.0.0.1:9999/ignored
```
";
        let refs = extract_chat_media_references(md);
        assert_eq!(refs.images.len(), 5);
        assert_eq!(refs.images[0].label, "가상 기준안");
        assert_eq!(
            refs.images[0].path,
            PathBuf::from("/private/var/folders/ab/shot1.png")
        );
        assert_eq!(refs.images[1].label, "다크 모드 대시보드");
        assert_eq!(
            refs.images[1].path,
            PathBuf::from("/private/var/folders/ab/My Shot 2.JPG")
        );
        assert_eq!(refs.images[2].label, "모바일 레이아웃");
        assert_eq!(
            refs.images[2].path,
            PathBuf::from("/private/var/folders/ab/shot3.webp")
        );
        assert_eq!(refs.images[3].label, "애니메이션 확인");
        assert_eq!(
            refs.images[3].path,
            PathBuf::from("/private/var/folders/ab/shot 4.gif")
        );
        assert_eq!(refs.images[4].label, "라이트 모드");
        assert_eq!(
            refs.images[4].path,
            PathBuf::from("/private/var/folders/ab/shot5.jpeg")
        );

        assert_eq!(refs.loopback_urls.len(), 2);
        assert_eq!(refs.loopback_urls[0].label, "로컬 미리보기");
        assert_eq!(refs.loopback_urls[0].url, "http://127.0.0.1:5173/preview");
        assert_eq!(refs.loopback_urls[1].url, "http://localhost:4317/bots");
    }

    #[test]
    fn loopback_policy_rejects_non_loopback_and_userinfo_spoofing() {
        assert!(is_allowed_loopback_preview_url("http://127.0.0.1:4317"));
        assert!(is_allowed_loopback_preview_url(
            "http://localhost:5173/app?tab=1"
        ));
        assert!(!is_allowed_loopback_preview_url("https://127.0.0.1:4317"));
        assert!(!is_allowed_loopback_preview_url("http://example.com:8080"));
        assert!(!is_allowed_loopback_preview_url(
            "http://localhost:4317@evil.com/"
        ));
        assert!(!is_allowed_loopback_preview_url("http://127.0.0.1:0/"));
        assert!(!is_allowed_loopback_preview_url("file:///etc/passwd"));
    }

    #[test]
    fn rejects_dotfiles_secret_directories_non_regular_files_and_oversize() {
        let root = unique_temp_dir("security");

        for secret_dir in [
            ".ssh",
            ".gnupg",
            ".aws",
            ".codex",
            ".claude",
            ".gemini",
            ".agentflow-desk",
        ] {
            let dir = root.join(secret_dir);
            std::fs::create_dir_all(&dir).expect("create secret dir");
            let file = dir.join("shot.png");
            write_tiny_png(&file, 8, 8);
            assert_eq!(
                validate_local_image_path(&file),
                Err(ImageLoadError::ForbiddenPath),
                "expected secret dir {secret_dir} to be blocked"
            );
        }

        let hidden_file = root.join(".hidden.png");
        write_tiny_png(&hidden_file, 8, 8);
        assert_eq!(
            validate_local_image_path(&hidden_file),
            Err(ImageLoadError::ForbiddenPath)
        );

        let missing = root.join("missing.png");
        assert_eq!(
            validate_local_image_path(&missing),
            Err(ImageLoadError::Missing)
        );

        let dir_named_png = root.join("folder.png");
        std::fs::create_dir_all(&dir_named_png).expect("create dir named png");
        assert_eq!(
            validate_local_image_path(&dir_named_png),
            Err(ImageLoadError::NotRegularFile)
        );

        let txt = root.join("notes.txt");
        std::fs::write(&txt, b"hello").expect("write txt");
        assert_eq!(
            validate_local_image_path(&txt),
            Err(ImageLoadError::UnsupportedExtension)
        );

        let oversize = root.join("huge.png");
        let file = File::create(&oversize).expect("create huge file");
        file.set_len(MAX_LOCAL_IMAGE_BYTES + 1)
            .expect("set oversize len");
        assert_eq!(
            validate_local_image_path(&oversize),
            Err(ImageLoadError::TooLarge)
        );

        #[cfg(unix)]
        {
            let secret_target = root.join(".ssh").join("shot.png");
            let symlink_path = root.join("innocent.png");
            std::os::unix::fs::symlink(&secret_target, &symlink_path).expect("create symlink");
            assert_eq!(
                validate_local_image_path(&symlink_path),
                Err(ImageLoadError::ForbiddenPath)
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn decodes_and_caches_images_without_rereading_disk_and_evicts_lru() {
        let root = unique_temp_dir("cache");
        let p1 = root.join("one.png");
        let p2 = root.join("two.png");
        let p3 = root.join("three.png");
        let corrupt = root.join("corrupt.png");
        write_tiny_png(&p1, 16, 12);
        write_tiny_png(&p2, 24, 18);
        write_tiny_png(&p3, 32, 20);
        std::fs::write(&corrupt, b"not a valid png").expect("write corrupt");

        let mut cache = LocalImageCache::new(2, MAX_CACHED_DECODED_BYTES);
        let d1 = cache.load_or_get(&p1).expect("decode p1");
        assert_eq!((d1.width, d1.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        let d1_again = cache.load_or_get(&p1).expect("cache hit p1");
        assert_eq!((d1_again.width, d1_again.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        let _ = cache.load_or_get(&p2).expect("decode p2");
        assert_eq!(cache.disk_load_count(), 2);
        assert_eq!(cache.len(), 2);

        let _ = cache.load_or_get(&p1).expect("touch p1");
        let _ = cache.load_or_get(&p3).expect("decode p3 evicts p2");
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.disk_load_count(), 3);

        let _ = cache.load_or_get(&p1).expect("p1 still cached");
        assert_eq!(cache.disk_load_count(), 3);

        let _ = cache.load_or_get(&p2).expect("p2 reloaded after eviction");
        assert_eq!(cache.disk_load_count(), 4);

        assert_eq!(
            cache.load_or_get(&corrupt).unwrap_err(),
            ImageLoadError::DecodeFailed
        );
        let loads_after_corrupt = cache.disk_load_count();
        assert_eq!(
            cache.load_or_get(&corrupt).unwrap_err(),
            ImageLoadError::DecodeFailed
        );
        assert_eq!(cache.disk_load_count(), loads_after_corrupt);

        let jpg_path = root.join("photo.jpg");
        let mut jpg_bytes = Vec::new();
        JpegEncoder::new(&mut jpg_bytes)
            .encode(&[180u8; 8 * 6 * 3], 8, 6, ExtendedColorType::Rgb8)
            .expect("encode jpeg");
        std::fs::write(&jpg_path, jpg_bytes).expect("write jpeg");
        let jpg_decoded = cache.load_or_get(&jpg_path).expect("decode jpeg");
        assert_eq!((jpg_decoded.width, jpg_decoded.height), (8, 6));

        let gif_path = root.join("anim.gif");
        let mut gif_bytes = Vec::new();
        GifEncoder::new(&mut gif_bytes)
            .encode(&[90u8; 4 * 5 * 4], 4, 5, ExtendedColorType::Rgba8)
            .expect("encode gif");
        std::fs::write(&gif_path, gif_bytes).expect("write gif");
        let gif_decoded = cache.load_or_get(&gif_path).expect("decode gif");
        assert_eq!((gif_decoded.width, gif_decoded.height), (4, 5));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reloads_cached_local_image_when_file_is_overwritten_or_deleted() {
        let root = unique_temp_dir("cache-overwrite");
        let path = root.join("chart.png");
        write_tiny_png(&path, 16, 12);

        let mut cache = LocalImageCache::new(4, MAX_CACHED_DECODED_BYTES);
        let first = cache.load_or_get(&path).expect("initial load");
        assert_eq!((first.width, first.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        let hit = cache.load_or_get(&path).expect("unchanged hit");
        assert_eq!((hit.width, hit.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        write_tiny_png(&path, 32, 24);
        let reloaded = cache.load_or_get(&path).expect("reloaded after overwrite");
        assert_eq!((reloaded.width, reloaded.height), (32, 24));
        assert_eq!(cache.disk_load_count(), 2);

        std::fs::remove_file(&path).expect("remove image");
        assert_eq!(
            cache.load_or_get(&path).unwrap_err(),
            ImageLoadError::Missing
        );
        assert_eq!(cache.disk_load_count(), 3);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn reloads_cached_local_image_on_atomic_rename_with_same_size_and_mtime() {
        let root = unique_temp_dir("cache-rename-same-stamp");
        let path = root.join("chart.png");
        let replacement = root.join("chart-next.png");

        let write_solid_png = |dest: &Path, shade: u8| {
            use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
            let pixels = vec![shade; 16 * 12 * 4];
            let mut bytes = Vec::new();
            PngEncoder::new(&mut bytes)
                .write_image(&pixels, 16, 12, ExtendedColorType::Rgba8)
                .expect("encode solid png");
            std::fs::write(dest, bytes).expect("write solid png");
        };

        write_solid_png(&path, 40);
        std::fs::copy(&path, &replacement).expect("copy replacement png");
        let len_a = std::fs::metadata(&path).expect("meta a").len();
        let len_b = std::fs::metadata(&replacement).expect("meta b").len();
        assert_eq!(len_a, len_b);
        let mtime = std::fs::metadata(&path)
            .expect("meta a")
            .modified()
            .expect("mtime a");
        std::fs::OpenOptions::new()
            .write(true)
            .open(&replacement)
            .expect("open replacement")
            .set_modified(mtime)
            .expect("set matching mtime");
        assert_eq!(
            std::fs::metadata(&replacement)
                .expect("meta b")
                .modified()
                .expect("mtime b"),
            mtime
        );

        let mut cache = LocalImageCache::new(4, MAX_CACHED_DECODED_BYTES);
        let _ = cache.load_or_get(&path).expect("initial load");
        assert_eq!(cache.disk_load_count(), 1);

        let ino_before = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&path).unwrap());
        std::fs::rename(&replacement, &path).expect("atomic rename");
        let ino_after = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&path).unwrap());
        assert_ne!(ino_before, ino_after);

        let _ = cache.load_or_get(&path).expect("reload after rename");
        assert_eq!(cache.disk_load_count(), 2);

        assert_eq!(
            cache.load_or_get(Path::new("/etc/passwd.png")).unwrap_err(),
            ImageLoadError::ForbiddenPath
        );
        assert_eq!(cache.disk_load_count(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn caches_symlink_image_hit_and_too_large_failure_stamp() {
        let root = unique_temp_dir("cache-symlink-and-too-large");
        let target = root.join("target.png");
        let link = root.join("link.png");
        write_tiny_png(&target, 16, 12);
        std::os::unix::fs::symlink(&target, &link).expect("create symlink");

        let mut cache = LocalImageCache::new(4, MAX_CACHED_DECODED_BYTES);
        let first = cache.load_or_get(&link).expect("first symlink load");
        assert_eq!((first.width, first.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        let second = cache.load_or_get(&link).expect("cached symlink hit");
        assert_eq!((second.width, second.height), (16, 12));
        assert_eq!(cache.disk_load_count(), 1);

        let oversize = root.join("oversize.png");
        let file = File::create(&oversize).expect("create oversize file");
        file.set_len(MAX_LOCAL_IMAGE_BYTES + 1)
            .expect("set oversize len");
        drop(file);

        assert_eq!(
            cache.load_or_get(&oversize).unwrap_err(),
            ImageLoadError::TooLarge
        );
        assert_eq!(cache.disk_load_count(), 2);
        assert_eq!(
            cache.load_or_get(&oversize).unwrap_err(),
            ImageLoadError::TooLarge
        );
        assert_eq!(cache.disk_load_count(), 2);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gallery_redraws_reuse_thumbnails_and_the_preview_stays_full_size() {
        let root = unique_temp_dir("gallery-redraw");
        let images: Vec<ChatImageRef> = (0..=MAX_CACHED_IMAGES)
            .map(|ix| {
                let path = root.join(format!("{ix}.png"));
                let (width, height) = if ix == 0 { (800, 500) } else { (8, 8) };
                write_tiny_png(&path, width, height);
                ChatImageRef {
                    label: format!("{ix}"),
                    raw_target: path.to_string_lossy().to_string(),
                    path,
                }
            })
            .collect();
        let palette = ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
        let draw = || {
            let _ = render_chat_image_gallery("gallery-redraw", 0, &images, palette, None);
            let cache = shared_thumbnail_cache().lock().expect("thumbnail cache");
            images
                .iter()
                .map(|item| match &cache.entries.get(&item.path)?.value {
                    CacheEntryValue::Loaded(decoded) => Some(decoded.image.id),
                    CacheEntryValue::Failed { .. } => None,
                })
                .collect::<Option<Vec<_>>>()
                .expect("every card image stays cached")
        };

        let first = draw();
        assert_eq!(draw(), first);

        let _ = render_image_preview_panel(
            &ImagePreviewGallery::new(images.clone(), 0).expect("preview gallery"),
            palette,
            ImagePreviewPanelCallbacks {
                on_prev: Arc::new(|| {}),
                on_next: Arc::new(|| {}),
                on_select: Arc::new(|_| {}),
                on_close: Arc::new(|| {}),
            },
        );
        let previews = shared_local_image_cache().lock().expect("preview cache");
        assert!(
            previews
                .entries
                .get(&images[0].path)
                .is_some_and(|entry| matches!(
                    &entry.value,
                    CacheEntryValue::Loaded(decoded) if decoded.image.size(0).width.0 == 800
                ))
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn thumbnails_fit_the_card_and_report_the_original_size() {
        let root = unique_temp_dir("thumbnail-size");
        let mut thumbnails = LocalImageCache::for_thumbnails();
        let mut previews = LocalImageCache::default();
        for (width, height, thumb_width, thumb_height) in [
            (2880, 1800, 392, 245),
            (8000, 6, 392, 1),
            (6, 8000, 1, 248),
            (393, 249, 391, 248),
            (300, 150, 300, 150),
        ] {
            let path = root.join(format!("{width}x{height}.png"));
            image::RgbImage::from_pixel(width, height, image::Rgb([200, 120, 40]))
                .save(&path)
                .expect("write png");
            let pixel_size = |decoded: &DecodedLocalImage| {
                let size = decoded.image.size(0);
                (size.width.0 as u32, size.height.0 as u32)
            };

            let thumbnail = thumbnails.load_or_get(&path).expect("decode thumbnail");
            assert_eq!((thumbnail.width, thumbnail.height), (width, height));
            assert_eq!(pixel_size(&thumbnail), (thumb_width, thumb_height));
            assert!(
                thumbnail
                    .image
                    .as_bytes(0)
                    .expect("thumbnail pixels")
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| *pixel == [40, 120, 200, 255])
            );

            let preview = previews.load_or_get(&path).expect("decode preview");
            assert_eq!((preview.width, preview.height), (width, height));
            assert_eq!(pixel_size(&preview), (width, height));
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shrinking_keeps_the_color_of_transparent_edges() {
        let orange = [230, 120, 40];
        let source = RgbaImage::from_fn(1000, 500, |x, y| match x {
            _ if (200..300).contains(&y) => Rgba([orange[0], orange[1], orange[2], 255]),
            0..300 => Rgba([0, 0, 0, 0]),
            300..700 => Rgba([orange[0], orange[1], orange[2], 255]),
            _ => Rgba([orange[0], orange[1], orange[2], 0]),
        });
        let shrunk = shrink_to_inline_card(DynamicImage::ImageRgba8(source));

        let visible = || shrunk.pixels().filter(|pixel| pixel[3] > 0);
        assert!(visible().all(|pixel| pixel.0[..3] == orange));
        assert_eq!(shrunk.get_pixel(274, 0)[3], 102);
        assert_eq!(shrunk.get_pixel(0, 78)[3], 153);
        assert_eq!(
            shrunk.get_pixel(shrunk.width() - 1, 0).0,
            [orange[0], orange[1], orange[2], 0]
        );
    }

    #[test]
    fn right_panel_slot_gallery_navigation_and_mutual_exclusion() {
        let items: Vec<ChatImageRef> = (1..=5)
            .map(|n| ChatImageRef {
                label: format!("시안 {n}"),
                raw_target: format!("/tmp/shot{n}.png"),
                path: PathBuf::from(format!("/tmp/shot{n}.png")),
            })
            .collect();

        let mut slot = RightPanelSlotState::new(false);
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::None
        );
        assert!(!slot.open_image_preview(Vec::new(), 0));

        assert!(slot.open_image_preview(items.clone(), 99));
        assert_eq!(slot.image_preview.as_ref().map(|g| g.active_index), Some(4));
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::ImagePreview
        );
        assert_eq!(
            slot.resolve_active_panel(false, true),
            ActiveRightPanel::ImagePreview
        );

        slot.next_image();
        assert_eq!(slot.image_preview.as_ref().map(|g| g.active_index), Some(0));
        slot.prev_image();
        assert_eq!(slot.image_preview.as_ref().map(|g| g.active_index), Some(4));
        slot.select_image(2);
        assert_eq!(slot.image_preview.as_ref().map(|g| g.active_index), Some(2));

        slot.open_qa_browser(true);
        assert!(slot.image_preview.is_none());
        assert_eq!(
            slot.resolve_active_panel(false, true),
            ActiveRightPanel::DiffOrBrowser
        );

        assert!(slot.open_image_preview(items, 1));
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::ImagePreview
        );
        assert!(slot.toggle_diff_pane());
        assert!(slot.image_preview.is_none());
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::DiffOrBrowser
        );

        slot.close_bots_browser();
        assert_eq!(
            slot.resolve_active_panel(false, true),
            ActiveRightPanel::None
        );

        slot.close_image_preview();
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::None
        );

        slot.open_live_surface();
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::LiveSurface
        );
        assert_eq!(
            slot.resolve_active_panel(false, true),
            ActiveRightPanel::None
        );
        assert!(slot.toggle_diff_pane());
        assert!(!slot.live_surface_open);
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::DiffOrBrowser
        );
        slot.open_live_surface();
        assert!(!slot.diff_open);
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::LiveSurface
        );
        slot.close_live_surface();
        assert_eq!(
            slot.resolve_active_panel(true, false),
            ActiveRightPanel::None
        );
    }

    #[test]
    fn allows_chat_attachments_under_agentflow_desk_while_blocking_other_dot_dirs() {
        assert!(!has_forbidden_path_component(Path::new(
            "/Users/alice/.agentflow-desk/chat-attachments/sessions/s1/shot.png"
        )));
        assert!(has_forbidden_path_component(Path::new(
            "/Users/alice/.agentflow-desk/secrets.png"
        )));
        assert!(has_forbidden_path_component(Path::new(
            "/Users/alice/.ssh/key.png"
        )));
        assert!(has_forbidden_path_component(Path::new(
            "/Users/alice/.agentflow-desk/chat-attachments/.hidden/shot.png"
        )));
    }

    #[test]
    fn clamps_or_stacks_right_drawer_by_available_viewport_width() {
        const SIDEBAR_W: f32 = 260.0;
        const DIFF_W: f32 = 380.0;

        let narrow_avail = available_workspace_width(760.0, SIDEBAR_W);
        assert_eq!(narrow_avail, 500.0);
        assert_eq!(
            resolve_right_drawer_layout(narrow_avail, DIFF_W),
            RightDrawerLayout::Stacked {
                height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
            }
        );
        assert_eq!(
            resolve_right_drawer_layout(narrow_avail, IMAGE_PREVIEW_PANE_WIDTH_PX),
            RightDrawerLayout::Stacked {
                height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
            }
        );

        let narrow_no_sidebar = available_workspace_width(760.0, 0.0);
        assert_eq!(
            resolve_right_drawer_layout(narrow_no_sidebar, DIFF_W),
            RightDrawerLayout::Side { width_px: DIFF_W }
        );
        assert_eq!(
            resolve_right_drawer_layout(narrow_no_sidebar, IMAGE_PREVIEW_PANE_WIDTH_PX),
            RightDrawerLayout::Side {
                width_px: IMAGE_PREVIEW_PANE_WIDTH_PX,
            }
        );

        let medium_avail = available_workspace_width(900.0, SIDEBAR_W);
        assert_eq!(medium_avail, 640.0);
        assert_eq!(
            resolve_right_drawer_layout(medium_avail, DIFF_W),
            RightDrawerLayout::Side { width_px: 320.0 }
        );
        assert_eq!(
            resolve_right_drawer_layout(medium_avail, IMAGE_PREVIEW_PANE_WIDTH_PX),
            RightDrawerLayout::Side { width_px: 320.0 }
        );
        assert!(medium_avail - 320.0 >= MIN_CHAT_COLUMN_WIDTH_PX);

        let wide_avail = available_workspace_width(1440.0, SIDEBAR_W);
        assert_eq!(wide_avail, 1180.0);
        assert_eq!(
            resolve_right_drawer_layout(wide_avail, DIFF_W),
            RightDrawerLayout::Side { width_px: DIFF_W }
        );
        assert_eq!(
            resolve_right_drawer_layout(wide_avail, IMAGE_PREVIEW_PANE_WIDTH_PX),
            RightDrawerLayout::Side {
                width_px: IMAGE_PREVIEW_PANE_WIDTH_PX,
            }
        );
        assert!(wide_avail - IMAGE_PREVIEW_PANE_WIDTH_PX >= MIN_CHAT_COLUMN_WIDTH_PX);

        assert_eq!(
            resolve_right_drawer_layout(available_workspace_width(840.0, SIDEBAR_W), DIFF_W),
            RightDrawerLayout::Side {
                width_px: MIN_RIGHT_DRAWER_SIDE_WIDTH_PX,
            }
        );
        assert_eq!(
            resolve_right_drawer_layout(available_workspace_width(839.0, SIDEBAR_W), DIFF_W),
            RightDrawerLayout::Stacked {
                height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
            }
        );
    }

    #[test]
    fn resizable_live_surface_drawer_clamps_steps_and_recovers_after_narrow_viewport() {
        let wide_avail = available_workspace_width(1440.0, 248.0);
        let preferred = 620.0;

        assert_eq!(
            resolve_resizable_right_drawer_layout(
                wide_avail,
                preferred,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side { width_px: 620.0 }
        );
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                wide_avail,
                120.0,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side {
                width_px: LIVE_SURFACE_MIN_WIDTH_PX,
            }
        );
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                wide_avail,
                1200.0,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side {
                width_px: LIVE_SURFACE_MAX_WIDTH_PX,
            }
        );
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                wide_avail,
                f32::NAN,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side {
                width_px: LIVE_SURFACE_MIN_WIDTH_PX,
            }
        );

        let tight_avail = available_workspace_width(820.0, 248.0);
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                tight_avail,
                preferred,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Stacked {
                height_ratio: COMPACT_RIGHT_DRAWER_HEIGHT_RATIO,
            }
        );
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                wide_avail,
                preferred,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side { width_px: 620.0 }
        );

        let widened = step_right_drawer_width(
            620.0,
            LIVE_SURFACE_RESIZE_STEP_PX,
            wide_avail,
            LIVE_SURFACE_MIN_WIDTH_PX,
            LIVE_SURFACE_MAX_WIDTH_PX,
        );
        assert_eq!(widened, 620.0 + LIVE_SURFACE_RESIZE_STEP_PX);
        let narrowed = step_right_drawer_width(
            LIVE_SURFACE_MIN_WIDTH_PX,
            -LIVE_SURFACE_RESIZE_STEP_PX,
            wide_avail,
            LIVE_SURFACE_MIN_WIDTH_PX,
            LIVE_SURFACE_MAX_WIDTH_PX,
        );
        assert_eq!(narrowed, LIVE_SURFACE_MIN_WIDTH_PX);
    }

    #[test]
    fn live_surface_with_thread_rail_folds_sidebar_first_when_tight() {
        const SIDEBAR: f32 = 248.0;
        const OVERVIEW: f32 = 268.0;

        assert!(!should_auto_collapse_sidebar_for_live_surface(
            1440.0, SIDEBAR, OVERVIEW, 440.0
        ));
        assert_eq!(
            live_surface_effective_sidebar_width(1440.0, SIDEBAR, OVERVIEW, 440.0),
            SIDEBAR
        );

        assert!(should_auto_collapse_sidebar_for_live_surface(
            1180.0, SIDEBAR, OVERVIEW, 440.0
        ));
        assert_eq!(
            live_surface_effective_sidebar_width(1180.0, SIDEBAR, OVERVIEW, 440.0),
            0.0
        );
        let avail_1180 = available_workspace_width(1180.0, OVERVIEW);
        assert_eq!(
            resolve_resizable_right_drawer_layout(
                avail_1180,
                440.0,
                LIVE_SURFACE_MIN_WIDTH_PX,
                LIVE_SURFACE_MAX_WIDTH_PX,
            ),
            RightDrawerLayout::Side { width_px: 440.0 }
        );
        assert!(avail_1180 - 440.0 >= MIN_CHAT_COLUMN_WIDTH_PX);

        assert!(should_auto_collapse_sidebar_for_live_surface(
            1440.0, SIDEBAR, OVERVIEW, 640.0
        ));
        assert_eq!(
            live_surface_effective_sidebar_width(1440.0, SIDEBAR, OVERVIEW, 640.0),
            0.0
        );

        assert!(!should_auto_collapse_sidebar_for_live_surface(
            1180.0, SIDEBAR, 0.0, 440.0
        ));
        assert_eq!(
            live_surface_effective_sidebar_width(1180.0, SIDEBAR, 0.0, 440.0),
            SIDEBAR
        );
        assert!(should_auto_collapse_sidebar_for_live_surface(
            1180.0, SIDEBAR, 0.0, 640.0
        ));
        assert_eq!(
            live_surface_effective_sidebar_width(1180.0, SIDEBAR, 0.0, 640.0),
            0.0
        );
    }
}
