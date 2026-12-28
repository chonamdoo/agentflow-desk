use std::sync::Arc;

use desk_protocol::file_viewer::{
    FileMetaResponse, FileViewerClientError, GalleryItem, MAX_IMAGE_PREVIEW_BYTES, ViewerKind,
    etags_match_strict, is_executable_gallery_item, is_strong_etag,
};
use gpui::{
    AnyElement, Div, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ObjectFit, ParentElement, RenderImage, Styled, StyledImage, div, img, px, rgb,
    rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ShortcutMods, ThemeMode, ThemePalette, border, component_size,
    danger_pill_colors, radius, space, type_scale,
};
use crate::ui_components::file_viewer::{
    MAX_CONFLICT_AUTO_RETRIES, RevocationAction, VersionConflictAction, decode_raster_preview_bytes,
};
use crate::ui_components::nara::NaraDisplayLang;

pub const MIN_LIGHTBOX_ZOOM: f32 = 1.0;
pub const MAX_LIGHTBOX_ZOOM: f32 = 5.0;
pub const LIGHTBOX_ZOOM_STEP: f32 = 1.25;
pub const LIGHTBOX_DOUBLE_CLICK_ZOOM: f32 = 2.0;

pub const LIGHTBOX_PAN_STEP: f32 = 48.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightboxKeyAction {
    None,
    Close,
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    ResetZoom,
    PanLeft,
    PanRight,
    PanUp,
    PanDown,
    Copy,
}

#[derive(Debug, Clone)]
pub struct LightboxSlide {
    pub item: GalleryItem,
    pub decoded: Option<Arc<RenderImage>>,
    pub raw_bytes: Option<Vec<u8>>,
    pub error: Option<String>,
}

pub fn is_gallery_item_eligible(item: &GalleryItem) -> bool {
    if is_executable_gallery_item(item) {
        return false;
    }
    if item.viewer_kind != ViewerKind::Image {
        return false;
    }
    if !item.previewable {
        return false;
    }
    if !is_strong_etag(&item.etag) {
        return false;
    }
    let effective_cap = item.max_preview_bytes.min(MAX_IMAGE_PREVIEW_BYTES);
    effective_cap > 0 && item.size_bytes <= effective_cap
}

pub fn handle_lightbox_key(key: &str, mods: ShortcutMods, allow_export: bool) -> LightboxKeyAction {
    let lower = key.to_ascii_lowercase();
    if lower == "escape" {
        return LightboxKeyAction::Close;
    }
    let has_primary = mods.primary || mods.ctrl;
    if has_primary && lower == "c" {
        return if allow_export {
            LightboxKeyAction::Copy
        } else {
            LightboxKeyAction::None
        };
    }
    if has_primary {
        return match lower.as_str() {
            "+" | "=" => LightboxKeyAction::ZoomIn,
            "-" | "_" => LightboxKeyAction::ZoomOut,
            "0" => LightboxKeyAction::ResetZoom,
            _ => LightboxKeyAction::None,
        };
    }
    if mods.alt {
        return LightboxKeyAction::None;
    }
    if mods.shift {
        return match lower.as_str() {
            "left" | "arrowleft" => LightboxKeyAction::PanLeft,
            "right" | "arrowright" => LightboxKeyAction::PanRight,
            "up" | "arrowup" => LightboxKeyAction::PanUp,
            "down" | "arrowdown" => LightboxKeyAction::PanDown,
            "+" | "=" => LightboxKeyAction::ZoomIn,
            "-" | "_" => LightboxKeyAction::ZoomOut,
            "0" => LightboxKeyAction::ResetZoom,
            _ => LightboxKeyAction::None,
        };
    }
    match lower.as_str() {
        "left" | "arrowleft" => LightboxKeyAction::Prev,
        "right" | "arrowright" => LightboxKeyAction::Next,
        "+" | "=" => LightboxKeyAction::ZoomIn,
        "-" | "_" => LightboxKeyAction::ZoomOut,
        "0" => LightboxKeyAction::ResetZoom,
        _ => LightboxKeyAction::None,
    }
}

pub fn lightbox_key_action_from_event(
    event: &KeyDownEvent,
    allow_export: bool,
) -> LightboxKeyAction {
    let mods = ShortcutMods {
        primary: event.keystroke.modifiers.platform,
        ctrl: event.keystroke.modifiers.control,
        alt: event.keystroke.modifiers.alt,
        shift: event.keystroke.modifiers.shift,
    };
    handle_lightbox_key(event.keystroke.key.as_str(), mods, allow_export)
}

#[derive(Debug, Clone)]
pub struct LightboxState {
    pub open: bool,
    pub project_id: Option<String>,
    pub lightbox_generation: u64,
    pub conflict_retry_count: u8,
    pub slides: Vec<LightboxSlide>,
    pub active_index: usize,
    pub zoom: f32,
    pub pan_x: f32,
    pub pan_y: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub allow_export: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    pub revoked_message: Option<String>,
}

impl Default for LightboxState {
    fn default() -> Self {
        Self::new(true)
    }
}

impl LightboxState {
    pub fn new(allow_export: bool) -> Self {
        Self {
            open: false,
            project_id: None,
            lightbox_generation: 0,
            conflict_retry_count: 0,
            slides: Vec::new(),
            active_index: 0,
            zoom: MIN_LIGHTBOX_ZOOM,
            pan_x: 0.0,
            pan_y: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            allow_export,
            status_message: None,
            error_message: None,
            revoked_message: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open_filtered(
        &mut self,
        project_id: String,
        items: Vec<GalleryItem>,
        initial_path: Option<&str>,
    ) -> bool {
        let slides: Vec<LightboxSlide> = items
            .into_iter()
            .filter(is_gallery_item_eligible)
            .map(|item| LightboxSlide {
                item,
                decoded: None,
                raw_bytes: None,
                error: None,
            })
            .collect();
        if slides.is_empty() {
            self.close();
            return false;
        }
        let active_index = initial_path
            .and_then(|target| slides.iter().position(|s| s.item.path == target))
            .unwrap_or(0);
        self.lightbox_generation = self.lightbox_generation.saturating_add(1);
        self.conflict_retry_count = 0;
        self.open = true;
        self.project_id = Some(project_id);
        self.slides = slides;
        self.active_index = active_index;
        self.reset_zoom();
        self.status_message = None;
        self.error_message = None;
        self.revoked_message = None;
        true
    }

    pub fn is_matching_request(
        &self,
        lightbox_generation: u64,
        project_id: &str,
        path: &str,
    ) -> bool {
        self.open
            && self.lightbox_generation == lightbox_generation
            && self.project_id.as_deref() == Some(project_id)
            && self.active_slide().is_some_and(|s| s.item.path == path)
    }

    pub fn set_viewport_size(&mut self, width: f32, height: f32) {
        self.viewport_width = width.max(0.0);
        self.viewport_height = height.max(0.0);
        self.clamp_pan();
    }

    pub fn active_slide(&self) -> Option<&LightboxSlide> {
        self.slides.get(self.active_index)
    }

    pub fn set_slide_image_with_bytes(
        &mut self,
        path: &str,
        etag: &str,
        decoded: Arc<RenderImage>,
        bytes: Vec<u8>,
    ) {
        if let Some(slide) = self
            .slides
            .iter_mut()
            .find(|s| s.item.path == path && s.item.etag == etag)
        {
            slide.decoded = Some(decoded);
            slide.raw_bytes = Some(bytes);
            slide.error = None;
        }
    }

    pub fn set_slide_error(&mut self, path: &str, message: String) {
        if let Some(slide) = self.slides.iter_mut().find(|s| s.item.path == path) {
            slide.decoded = None;
            slide.raw_bytes = None;
            slide.error = Some(message);
        }
    }

    pub fn apply_raw_result(
        &mut self,
        lightbox_generation: u64,
        project_id: &str,
        path: &str,
        expected_etag: &str,
        result: Result<(String, Vec<u8>), FileViewerClientError>,
    ) -> (RevocationAction, VersionConflictAction) {
        if let Err(ref err) = result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, VersionConflictAction::None);
        }
        if !self.is_matching_request(lightbox_generation, project_id, path) {
            return (RevocationAction::None, VersionConflictAction::None);
        }
        match result {
            Ok((resp_etag, bytes)) => {
                let slide_etag = self.active_slide().map(|s| s.item.etag.clone());
                if !etags_match_strict(expected_etag, &resp_etag)
                    || slide_etag
                        .as_deref()
                        .is_none_or(|cur| !etags_match_strict(cur, &resp_etag))
                {
                    return (
                        RevocationAction::None,
                        self.handle_slide_conflict(project_id, path),
                    );
                }
                match decode_raster_preview_bytes(&bytes) {
                    Ok(decoded) => {
                        self.conflict_retry_count = 0;
                        self.set_slide_image_with_bytes(path, &resp_etag, decoded, bytes);
                    }
                    Err(err) => {
                        self.set_slide_error(path, err);
                    }
                }
                (RevocationAction::None, VersionConflictAction::None)
            }
            Err(err) if err.is_version_conflict() => (
                RevocationAction::None,
                self.handle_slide_conflict(project_id, path),
            ),
            Err(err) => {
                self.set_slide_error(path, err.to_string());
                (RevocationAction::None, VersionConflictAction::None)
            }
        }
    }

    fn handle_slide_conflict(&mut self, project_id: &str, path: &str) -> VersionConflictAction {
        if let Some(slide) = self.slides.iter_mut().find(|s| s.item.path == path) {
            slide.decoded = None;
            slide.raw_bytes = None;
            slide.item.etag.clear();
            slide.error = Some("파일이 바뀌었어요. 다시 불러오는 중이에요.".to_string());
        }
        if self.conflict_retry_count < MAX_CONFLICT_AUTO_RETRIES {
            self.conflict_retry_count = self.conflict_retry_count.saturating_add(1);
            VersionConflictAction::RefetchMeta {
                project_id: project_id.to_string(),
                path: path.to_string(),
            }
        } else {
            if let Some(slide) = self.slides.iter_mut().find(|s| s.item.path == path) {
                slide.error = Some("파일이 바뀌었어요. 다시 열어 주세요.".to_string());
            }
            VersionConflictAction::None
        }
    }

    pub fn apply_slide_meta_result(
        &mut self,
        lightbox_generation: u64,
        project_id: &str,
        path: &str,
        result: Result<FileMetaResponse, FileViewerClientError>,
    ) -> (RevocationAction, Option<(String, String, String, u64, u64)>) {
        if let Err(ref err) = result
            && err.is_auth_revoked()
        {
            self.wipe_on_revocation();
            return (RevocationAction::WipeAll, None);
        }
        if !self.is_matching_request(lightbox_generation, project_id, path) {
            return (RevocationAction::None, None);
        }
        match result {
            Ok(meta) => {
                let Some(slide) = self.slides.get_mut(self.active_index) else {
                    return (RevocationAction::None, None);
                };
                let updated = GalleryItem {
                    index: slide.item.index,
                    path: meta.path,
                    name: meta.name,
                    size_bytes: meta.size_bytes,
                    etag: meta.etag.trim().to_string(),
                    viewer_kind: meta.viewer_kind,
                    mime_type: meta.mime_type,
                    is_executable: meta.is_executable,
                    previewable: meta.previewable,
                    max_preview_bytes: meta.max_preview_bytes,
                };
                if !is_gallery_item_eligible(&updated) {
                    slide.decoded = None;
                    slide.raw_bytes = None;
                    slide.item.etag.clear();
                    slide.error = Some("이 파일은 더 이상 미리볼 수 없어요.".to_string());
                    return (RevocationAction::None, None);
                }
                let next_path = updated.path.clone();
                let next_etag = updated.etag.clone();
                let next_cap = updated.max_preview_bytes;
                slide.item = updated;
                slide.decoded = None;
                slide.raw_bytes = None;
                slide.error = None;
                self.error_message = None;
                self.status_message = None;
                (
                    RevocationAction::None,
                    Some((
                        project_id.to_string(),
                        next_path,
                        next_etag,
                        next_cap,
                        lightbox_generation,
                    )),
                )
            }
            Err(err) => {
                self.set_slide_error(path, err.to_string());
                (RevocationAction::None, None)
            }
        }
    }

    pub fn prev(&mut self) -> bool {
        if self.active_index == 0 {
            return false;
        }
        self.lightbox_generation = self.lightbox_generation.saturating_add(1);
        self.conflict_retry_count = 0;
        self.active_index -= 1;
        self.status_message = None;
        self.error_message = None;
        self.reset_zoom();
        true
    }

    pub fn next(&mut self) -> bool {
        if self.active_index + 1 >= self.slides.len() {
            return false;
        }
        self.lightbox_generation = self.lightbox_generation.saturating_add(1);
        self.conflict_retry_count = 0;
        self.active_index += 1;
        self.status_message = None;
        self.error_message = None;
        self.reset_zoom();
        true
    }

    pub fn set_zoom(&mut self, next_zoom: f32) {
        let clamped = if next_zoom.is_finite() {
            next_zoom.clamp(MIN_LIGHTBOX_ZOOM, MAX_LIGHTBOX_ZOOM)
        } else {
            MIN_LIGHTBOX_ZOOM
        };
        self.zoom = clamped;
        self.clamp_pan();
    }

    pub fn zoom_in(&mut self) {
        self.set_zoom(self.zoom * LIGHTBOX_ZOOM_STEP);
    }

    pub fn zoom_out(&mut self) {
        self.set_zoom(self.zoom / LIGHTBOX_ZOOM_STEP);
    }

    pub fn reset_zoom(&mut self) {
        self.zoom = MIN_LIGHTBOX_ZOOM;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    pub fn toggle_double_click_zoom(&mut self) {
        if (self.zoom - MIN_LIGHTBOX_ZOOM).abs() < 0.01 {
            self.set_zoom(LIGHTBOX_DOUBLE_CLICK_ZOOM);
        } else {
            self.reset_zoom();
        }
    }

    pub fn pan_by(&mut self, dx: f32, dy: f32) {
        if self.zoom <= MIN_LIGHTBOX_ZOOM {
            self.pan_x = 0.0;
            self.pan_y = 0.0;
            return;
        }
        self.pan_x += dx;
        self.pan_y += dy;
        self.clamp_pan();
    }

    pub fn max_pan_bounds(&self) -> (f32, f32) {
        if self.zoom <= MIN_LIGHTBOX_ZOOM {
            return (0.0, 0.0);
        }
        let max_x = (self.viewport_width * (self.zoom - 1.0)) * 0.5;
        let max_y = (self.viewport_height * (self.zoom - 1.0)) * 0.5;
        (max_x.max(0.0), max_y.max(0.0))
    }

    fn clamp_pan(&mut self) {
        let (max_x, max_y) = self.max_pan_bounds();
        self.pan_x = if self.pan_x.is_finite() {
            self.pan_x.clamp(-max_x, max_x)
        } else {
            0.0
        };
        self.pan_y = if self.pan_y.is_finite() {
            self.pan_y.clamp(-max_y, max_y)
        } else {
            0.0
        };
    }

    pub fn can_export_active(&self) -> bool {
        self.allow_export
            && self
                .active_slide()
                .is_some_and(|s| is_gallery_item_eligible(&s.item))
    }

    pub fn close(&mut self) {
        self.lightbox_generation = self.lightbox_generation.saturating_add(1);
        self.conflict_retry_count = 0;
        self.open = false;
        self.project_id = None;
        self.slides.clear();
        self.active_index = 0;
        self.status_message = None;
        self.error_message = None;
        self.reset_zoom();
        self.revoked_message = None;
    }

    pub fn wipe_on_revocation(&mut self) {
        self.lightbox_generation = self.lightbox_generation.saturating_add(1);
        self.conflict_retry_count = 0;
        self.open = false;
        self.project_id = None;
        self.slides.clear();
        self.active_index = 0;
        self.status_message = None;
        self.error_message = None;
        self.reset_zoom();
        self.revoked_message = Some("이 파일을 볼 권한이 없어요".to_string());
    }
}

pub struct MediaLightboxCallbacks {
    pub on_prev: Arc<dyn Fn() + Send + Sync>,
    pub on_next: Arc<dyn Fn() + Send + Sync>,
    pub on_zoom_in: Arc<dyn Fn() + Send + Sync>,
    pub on_zoom_out: Arc<dyn Fn() + Send + Sync>,
    pub on_reset_zoom: Arc<dyn Fn() + Send + Sync>,
    pub on_double_click: Arc<dyn Fn() + Send + Sync>,
    pub on_export: Arc<dyn Fn() + Send + Sync>,
    pub on_copy: Arc<dyn Fn() + Send + Sync>,
    pub on_close: Arc<dyn Fn() + Send + Sync>,
}

impl Default for MediaLightboxCallbacks {
    fn default() -> Self {
        Self {
            on_prev: Arc::new(|| {}),
            on_next: Arc::new(|| {}),
            on_zoom_in: Arc::new(|| {}),
            on_zoom_out: Arc::new(|| {}),
            on_reset_zoom: Arc::new(|| {}),
            on_double_click: Arc::new(|| {}),
            on_export: Arc::new(|| {}),
            on_copy: Arc::new(|| {}),
            on_close: Arc::new(|| {}),
        }
    }
}

pub fn render_media_lightbox(
    state: &LightboxState,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
    focus_handle: &FocusHandle,
    callbacks: MediaLightboxCallbacks,
) -> Div {
    let stage_palette = ThemePalette::for_mode(ThemeMode::Dark);
    let total = state.slides.len();
    let active = state.active_slide();
    let header_title = match active {
        Some(slide) if total > 0 => {
            format!("{} ({}/{})", slide.item.name, state.active_index + 1, total)
        }
        _ => lang.text("미디어 보기", "Media viewer").to_string(),
    };

    let mut header_right = div().flex().items_center().gap(px(space::S2U));
    let has_copyable_slide = active.is_some();
    let has_exportable_bytes = active.is_some_and(|s| s.raw_bytes.is_some());
    if state.can_export_active() && has_copyable_slide {
        let on_copy = Arc::clone(&callbacks.on_copy);
        header_right = header_right.child(render_lightbox_button(
            "ml-copy",
            lang.text("복사", "Copy"),
            stage_palette,
            move || on_copy(),
        ));
    }
    if state.can_export_active() && has_exportable_bytes {
        let on_export = Arc::clone(&callbacks.on_export);
        header_right = header_right.child(render_lightbox_button(
            "ml-export",
            lang.text("저장", "Save"),
            stage_palette,
            move || on_export(),
        ));
    }
    let on_close = Arc::clone(&callbacks.on_close);
    header_right = header_right.child(
        div()
            .id("ml-close")
            .size(px(component_size::CONTROL_MD))
            .rounded(px(radius::SM))
            .bg(rgb(stage_palette.s2))
            .border(px(border::HAIRLINE))
            .border_color(rgba(stage_palette.line))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, _, _| on_close())
            .child(icon_svg(
                IconName::Close,
                component_size::ICON_MD,
                Hsla::from(rgb(stage_palette.fg)),
            )),
    );

    let header = div()
        .flex_shrink_0()
        .w_full()
        .px(px(space::S4U))
        .py(px(space::S3U))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(type_scale::TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(stage_palette.fg))
                .child(header_title),
        )
        .child(header_right);

    let on_dbl = Arc::clone(&callbacks.on_double_click);
    let stage_content: AnyElement = match active {
        Some(slide) => {
            if let Some(decoded) = slide.decoded.as_ref() {
                let zoomed = state.zoom > MIN_LIGHTBOX_ZOOM + 0.001;
                let image_el = if zoomed {
                    let stage_w = (state.viewport_width - 160.0).max(320.0);
                    let stage_h = (state.viewport_height - 160.0).max(240.0);
                    div()
                        .relative()
                        .left(px(state.pan_x))
                        .top(px(state.pan_y))
                        .w(px(stage_w * state.zoom))
                        .h(px(stage_h * state.zoom))
                        .flex_shrink_0()
                        .child(
                            img(gpui::ImageSource::Render(decoded.clone()))
                                .w_full()
                                .h_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element()
                } else {
                    img(gpui::ImageSource::Render(decoded.clone()))
                        .w_full()
                        .h_full()
                        .object_fit(ObjectFit::Contain)
                        .into_any_element()
                };
                div()
                    .id("ml-stage-image")
                    .flex_1()
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |ev, _, _| {
                        if ev.click_count >= 2 {
                            on_dbl();
                        }
                    })
                    .child(image_el)
                    .into_any_element()
            } else if let Some(err) = slide.error.as_ref() {
                div()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(stage_palette.failed))
                    .child(err.clone())
                    .into_any_element()
            } else {
                div()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(stage_palette.fg3))
                    .child(lang.text("이미지를 불러오는 중이에요...", "Loading image..."))
                    .into_any_element()
            }
        }
        None => div()
            .text_size(px(type_scale::BODY))
            .text_color(rgb(stage_palette.fg3))
            .child(lang.text("표시할 이미지가 없어요.", "No image to display."))
            .into_any_element(),
    };

    let mut stage_row = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .px(px(space::S4U))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U));

    if total > 1 && state.active_index > 0 {
        let on_prev = Arc::clone(&callbacks.on_prev);
        stage_row = stage_row.child(render_lightbox_button(
            "ml-prev",
            lang.text("이전", "Prev"),
            stage_palette,
            move || on_prev(),
        ));
    }
    stage_row = stage_row.child(stage_content);
    if total > 1 && state.active_index + 1 < total {
        let on_next = Arc::clone(&callbacks.on_next);
        stage_row = stage_row.child(render_lightbox_button(
            "ml-next",
            lang.text("다음", "Next"),
            stage_palette,
            move || on_next(),
        ));
    }

    let on_zoom_out = Arc::clone(&callbacks.on_zoom_out);
    let on_reset = Arc::clone(&callbacks.on_reset_zoom);
    let on_zoom_in = Arc::clone(&callbacks.on_zoom_in);
    let zoom_pct = format!("{}%", (state.zoom * 100.0).round() as i32);
    let footer = div()
        .flex_shrink_0()
        .w_full()
        .px(px(space::S4U))
        .py(px(space::S3U))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::S2U))
        .child(render_lightbox_button(
            "ml-zoom-out",
            "-",
            stage_palette,
            move || on_zoom_out(),
        ))
        .child(
            div()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .text_color(rgb(stage_palette.fg2))
                .child(zoom_pct),
        )
        .child(render_lightbox_button(
            "ml-zoom-in",
            "+",
            stage_palette,
            move || on_zoom_in(),
        ))
        .child(render_lightbox_button(
            "ml-zoom-reset",
            lang.text("맞춤", "Fit"),
            stage_palette,
            move || on_reset(),
        ));

    let mut card = div()
        .w_full()
        .h_full()
        .rounded(px(radius::LG))
        .bg(rgb(stage_palette.sunk))
        .border(px(border::HAIRLINE))
        .border_color(rgba(stage_palette.line))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header);
    if let Some(status) = state.status_message.as_deref() {
        card = card.child(
            div()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S1_5U))
                .bg(rgb(stage_palette.s1))
                .border_b_1()
                .border_color(rgba(stage_palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(stage_palette.fg2))
                .child(status.to_string()),
        );
    }
    if let Some(err) = state.error_message.as_deref() {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(stage_palette);
        card = card.child(
            div()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S1_5U))
                .bg(danger_bg)
                .border_b_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg)
                .child(err.to_string()),
        );
    }
    card = card.child(stage_row).child(footer);

    div()
        .track_focus(focus_handle)
        .absolute()
        .inset_0()
        .w_full()
        .h_full()
        .occlude()
        .bg(rgba(palette.scrim))
        .p(px(space::S6U))
        .flex()
        .items_center()
        .justify_center()
        .child(card)
}

fn render_lightbox_button(
    id: &'static str,
    label: &'static str,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .cursor_pointer()
        .text_size(px(type_scale::UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg))
        .hover(|s| s.bg(rgb(palette.s3)))
        .on_mouse_down(MouseButton::Left, move |_, _, _| on_click())
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gallery_item(
        path: &str,
        kind: ViewerKind,
        is_executable: bool,
        previewable: bool,
        size_bytes: u64,
    ) -> GalleryItem {
        GalleryItem {
            index: 0,
            path: path.to_string(),
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            size_bytes,
            etag: "\"0123456789abcdef\"".to_string(),
            viewer_kind: kind,
            mime_type: "image/png".to_string(),
            is_executable,
            previewable,
            max_preview_bytes: kind.max_preview_bytes(),
        }
    }

    #[test]
    fn gallery_eligibility_excludes_svg_exec_non_previewable_and_oversized() {
        let ok = gallery_item("a.png", ViewerKind::Image, false, true, 1024);
        let svg = gallery_item("b.svg", ViewerKind::Svg, false, true, 512);
        let exec = gallery_item("c.png", ViewerKind::Image, true, true, 512);
        let exec_kind = gallery_item("d.bin", ViewerKind::Executable, false, true, 512);
        let no_preview = gallery_item("e.png", ViewerKind::Image, false, false, 512);
        let oversized = gallery_item(
            "f.png",
            ViewerKind::Image,
            false,
            true,
            MAX_IMAGE_PREVIEW_BYTES + 1,
        );
        let mut weak_etag = ok.clone();
        weak_etag.etag = "W/\"weak\"".to_string();

        assert!(is_gallery_item_eligible(&ok));
        assert!(!is_gallery_item_eligible(&svg));
        assert!(!is_gallery_item_eligible(&exec));
        assert!(!is_gallery_item_eligible(&exec_kind));
        assert!(!is_gallery_item_eligible(&no_preview));
        assert!(!is_gallery_item_eligible(&oversized));
        assert!(!is_gallery_item_eligible(&weak_etag));

        let mut lb = LightboxState::new(true);
        assert!(lb.open_filtered(
            "p1".to_string(),
            vec![svg, exec, exec_kind, no_preview, oversized, weak_etag, ok],
            None
        ));
        assert_eq!(lb.slides.len(), 1);
        assert_eq!(lb.slides[0].item.path, "a.png");
    }

    #[test]
    fn zoom_pan_clamping_double_click_and_no_wrap_navigation() {
        let mut lb = LightboxState::new(true);
        lb.set_viewport_size(1000.0, 600.0);
        let a = gallery_item("1.png", ViewerKind::Image, false, true, 10);
        let b = gallery_item("2.png", ViewerKind::Image, false, true, 10);
        assert!(lb.open_filtered("p1".to_string(), vec![a, b], Some("1.png")));

        assert!(!lb.prev());
        assert_eq!(lb.active_index, 0);

        lb.set_zoom(99.0);
        assert_eq!(lb.zoom, MAX_LIGHTBOX_ZOOM);
        lb.pan_by(50_000.0, -50_000.0);
        let (max_x, max_y) = lb.max_pan_bounds();
        assert_eq!(lb.pan_x, max_x);
        assert_eq!(lb.pan_y, -max_y);

        lb.set_zoom(0.1);
        assert_eq!(lb.zoom, MIN_LIGHTBOX_ZOOM);
        assert_eq!((lb.pan_x, lb.pan_y), (0.0, 0.0));

        lb.toggle_double_click_zoom();
        assert_eq!(lb.zoom, LIGHTBOX_DOUBLE_CLICK_ZOOM);
        lb.toggle_double_click_zoom();
        assert_eq!(lb.zoom, MIN_LIGHTBOX_ZOOM);

        assert!(lb.next());
        assert_eq!(lb.active_index, 1);
        assert!(!lb.next());
        assert_eq!(lb.active_index, 1);
    }

    #[test]
    fn keyboard_shortcuts_match_mac_cmd_and_win_ctrl_and_gate_copy() {
        let plain = ShortcutMods::default();
        let cmd = ShortcutMods {
            primary: true,
            ..ShortcutMods::default()
        };
        let ctrl = ShortcutMods {
            ctrl: true,
            ..ShortcutMods::default()
        };
        assert_eq!(
            handle_lightbox_key("escape", plain, false),
            LightboxKeyAction::Close
        );
        assert_eq!(
            handle_lightbox_key("left", plain, true),
            LightboxKeyAction::Prev
        );
        assert_eq!(
            handle_lightbox_key("right", plain, true),
            LightboxKeyAction::Next
        );
        assert_eq!(
            handle_lightbox_key("+", plain, true),
            LightboxKeyAction::ZoomIn
        );
        assert_eq!(
            handle_lightbox_key("-", plain, true),
            LightboxKeyAction::ZoomOut
        );
        assert_eq!(
            handle_lightbox_key("0", plain, true),
            LightboxKeyAction::ResetZoom
        );
        assert_eq!(
            handle_lightbox_key("=", cmd, true),
            LightboxKeyAction::ZoomIn
        );
        assert_eq!(
            handle_lightbox_key("-", ctrl, true),
            LightboxKeyAction::ZoomOut
        );
        assert_eq!(
            handle_lightbox_key("0", cmd, true),
            LightboxKeyAction::ResetZoom
        );
        assert_eq!(handle_lightbox_key("c", cmd, true), LightboxKeyAction::Copy);
        assert_eq!(
            handle_lightbox_key("c", ctrl, false),
            LightboxKeyAction::None
        );
    }

    #[test]
    fn revocation_wipes_lightbox_slides_and_closes() {
        let mut lb = LightboxState::new(true);
        let a = gallery_item("1.png", ViewerKind::Image, false, true, 10);
        assert!(lb.open_filtered("p1".to_string(), vec![a], None));
        assert!(lb.is_open());
        lb.wipe_on_revocation();
        assert!(!lb.is_open());
        assert!(lb.slides.is_empty());
        assert!(lb.project_id.is_none());
        assert!(lb.revoked_message.is_some());
    }

    #[test]
    fn stale_lightbox_raw_ignored_except_revocation_and_conflicts_bounded() {
        let mut lb = LightboxState::new(true);
        let a = gallery_item("1.png", ViewerKind::Image, false, true, 10);
        let b = gallery_item("2.png", ViewerKind::Image, false, true, 10);
        assert!(lb.open_filtered("p1".to_string(), vec![a, b], Some("1.png")));
        let g1 = lb.lightbox_generation;
        assert!(lb.next());
        let g2 = lb.lightbox_generation;
        assert_ne!(g1, g2);

        let (rev, conflict) = lb.apply_raw_result(
            g1,
            "p1",
            "1.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::Transport {
                message: "late err".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert!(lb.slides[0].error.is_none());

        let (rev, conflict) = lb.apply_raw_result(
            g2,
            "p2",
            "2.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::Transport {
                message: "wrong project".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(conflict, VersionConflictAction::None);
        assert!(lb.slides[1].error.is_none());

        let (_, c1) = lb.apply_raw_result(
            g2,
            "p1",
            "2.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "changed".to_string(),
            }),
        );
        assert_eq!(
            c1,
            VersionConflictAction::RefetchMeta {
                project_id: "p1".to_string(),
                path: "2.png".to_string(),
            }
        );
        let (_, c2) = lb.apply_raw_result(
            g2,
            "p1",
            "2.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::VersionConflict {
                status: 409,
                message: "changed again".to_string(),
            }),
        );
        assert_eq!(c2, VersionConflictAction::None);

        let (rev, _) = lb.apply_raw_result(
            g1,
            "other",
            "1.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::AuthRevoked {
                status: 403,
                message: "revoked".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::WipeAll);
        assert!(!lb.is_open());
    }

    #[test]
    fn lightbox_slide_conflict_meta_updates_only_slide_and_enforces_eligibility() {
        let mut lb = LightboxState::new(true);
        let slide_a = gallery_item("1.png", ViewerKind::Image, false, true, 10);
        let slide_b = gallery_item("2.png", ViewerKind::Image, false, true, 10);
        assert!(lb.open_filtered("p1".to_string(), vec![slide_a, slide_b], Some("2.png")));
        let lb_gen = lb.lightbox_generation;

        let (_, conflict) = lb.apply_raw_result(
            lb_gen,
            "p1",
            "2.png",
            "\"0123456789abcdef\"",
            Err(FileViewerClientError::VersionConflict {
                status: 412,
                message: "changed".to_string(),
            }),
        );
        assert_eq!(
            conflict,
            VersionConflictAction::RefetchMeta {
                project_id: "p1".to_string(),
                path: "2.png".to_string(),
            }
        );

        let mut fv = crate::ui_components::file_viewer::FileViewerState::new(true);
        let fv_gen = fv.begin_open("p1".to_string(), "docs/readme.md".to_string());
        let fv_etag = "\"aaaaaaaaaaaaaaaa\"";
        let fv_meta = FileMetaResponse {
            exists: true,
            path: "docs/readme.md".to_string(),
            name: "readme.md".to_string(),
            size_bytes: 5,
            etag: fv_etag.to_string(),
            viewer_kind: ViewerKind::Markdown,
            mime_type: "text/markdown".to_string(),
            is_executable: false,
            previewable: true,
            max_preview_bytes: ViewerKind::Markdown.max_preview_bytes(),
        };
        let _ = fv.apply_meta_result(fv_gen, Ok(fv_meta));

        let stale_res = lb.apply_slide_meta_result(
            lb_gen.saturating_sub(1),
            "p1",
            "2.png",
            Ok(FileMetaResponse {
                exists: true,
                path: "2.png".to_string(),
                name: "2.png".to_string(),
                size_bytes: 20,
                etag: "\"fedcba9876543210\"".to_string(),
                viewer_kind: ViewerKind::Image,
                mime_type: "image/png".to_string(),
                is_executable: false,
                previewable: true,
                max_preview_bytes: MAX_IMAGE_PREVIEW_BYTES,
            }),
        );
        assert_eq!(stale_res, (RevocationAction::None, None));

        let next_etag = "\"bbbbbbbbbbbbbbbb\"";
        let (rev, reload) = lb.apply_slide_meta_result(
            lb_gen,
            "p1",
            "2.png",
            Ok(FileMetaResponse {
                exists: true,
                path: "2.png".to_string(),
                name: "2.png".to_string(),
                size_bytes: 42,
                etag: next_etag.to_string(),
                viewer_kind: ViewerKind::Image,
                mime_type: "image/png".to_string(),
                is_executable: false,
                previewable: true,
                max_preview_bytes: MAX_IMAGE_PREVIEW_BYTES,
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(
            reload,
            Some((
                "p1".to_string(),
                "2.png".to_string(),
                next_etag.to_string(),
                MAX_IMAGE_PREVIEW_BYTES,
                lb_gen,
            ))
        );
        assert_eq!(lb.slides[1].item.etag, next_etag);
        assert_eq!(lb.slides[0].item.etag, "\"0123456789abcdef\"");
        assert_eq!(fv.path.as_deref(), Some("docs/readme.md"));
        assert_eq!(fv.active_etag.as_deref(), Some(fv_etag));
        assert_eq!(fv.request_generation, fv_gen);

        let (rev, reload) = lb.apply_slide_meta_result(
            lb_gen,
            "p1",
            "2.png",
            Ok(FileMetaResponse {
                exists: true,
                path: "2.png".to_string(),
                name: "2.png".to_string(),
                size_bytes: 42,
                etag: "\"cccccccccccccccc\"".to_string(),
                viewer_kind: ViewerKind::Svg,
                mime_type: "image/svg+xml".to_string(),
                is_executable: false,
                previewable: true,
                max_preview_bytes: MAX_IMAGE_PREVIEW_BYTES,
            }),
        );
        assert_eq!(rev, RevocationAction::None);
        assert_eq!(reload, None);
        assert!(lb.slides[1].error.is_some());
        assert!(lb.slides[1].item.etag.is_empty());

        let (rev, reload) = lb.apply_slide_meta_result(
            lb_gen,
            "p1",
            "2.png",
            Err(FileViewerClientError::AuthRevoked {
                status: 403,
                message: "forbidden".to_string(),
            }),
        );
        assert_eq!(rev, RevocationAction::WipeAll);
        assert_eq!(reload, None);
        assert!(!lb.is_open());
    }
}
