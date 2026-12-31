use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use desk_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceFrameCodec, LiveSurfaceFrameHeader,
    LiveSurfaceNormalizedPoint,
};
use gpui::{
    AvailableSpace, Bounds, ContentMask, IntoElement, ObjectFit, Pixels, RenderImage, Styled,
    StyledImage, canvas, img, point, px, size,
};
use image::{Frame, ImageFormat, ImageReader, Limits};

const MAX_FRAME_SIDE: u32 = 8192;

#[derive(Debug)]
pub struct LiveSurfaceFrame {
    pub image: Arc<RenderImage>,
    raw_bgra: Arc<[u8]>,
    encoded_bytes: Arc<[u8]>,
    rotated_image: OnceLock<Arc<RenderImage>>,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    pub codec: LiveSurfaceFrameCodec,
}

pub fn rotate_bgra_90_cw(width: u32, height: u32, src: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let expected = w.checked_mul(h)?.checked_mul(4)?;
    if w == 0 || h == 0 || src.len() != expected {
        return None;
    }
    let mut dst = vec![0u8; expected];
    for y in 0..h {
        let nx = h - 1 - y;
        for x in 0..w {
            let src_idx = (y * w + x) * 4;
            let dst_idx = (x * h + nx) * 4;
            dst[dst_idx..dst_idx + 4].copy_from_slice(&src[src_idx..src_idx + 4]);
        }
    }
    Some((height, width, dst))
}

impl LiveSurfaceFrame {
    pub fn decode(header: LiveSurfaceFrameHeader, payload: &[u8]) -> image::ImageResult<Self> {
        if payload.is_empty() || payload.len() > LIVE_SURFACE_MAX_FRAME_BYTES {
            return Err(image::ImageError::Limits(
                image::error::LimitError::from_kind(
                    image::error::LimitErrorKind::InsufficientMemory,
                ),
            ));
        }
        let format = match header.codec {
            LiveSurfaceFrameCodec::Jpeg => ImageFormat::Jpeg,
            LiveSurfaceFrameCodec::Png => ImageFormat::Png,
        };
        let mut reader = ImageReader::with_format(Cursor::new(payload), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_FRAME_SIDE);
        limits.max_image_height = Some(MAX_FRAME_SIDE);
        reader.limits(limits);
        let mut pixels = reader.decode()?.into_rgba8();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let (width, height) = pixels.dimensions();
        let raw_bgra: Arc<[u8]> = Arc::from(pixels.as_raw().as_slice());
        let encoded_bytes: Arc<[u8]> = Arc::from(payload);
        let image = Arc::new(RenderImage::new([Frame::new(
            crate::features::isolate_metal_atlas_tile(pixels),
        )]));
        Ok(Self {
            image,
            raw_bgra,
            encoded_bytes,
            rotated_image: OnceLock::new(),
            width,
            height,
            generation: header.generation,
            codec: header.codec,
        })
    }

    pub fn capture_extension(&self) -> &'static str {
        match self.codec {
            LiveSurfaceFrameCodec::Png => "png",
            LiveSurfaceFrameCodec::Jpeg => "jpg",
        }
    }

    pub fn capture_bytes(&self) -> Arc<[u8]> {
        Arc::clone(&self.encoded_bytes)
    }

    pub fn display_dimensions(&self, rotated: bool) -> (u32, u32) {
        if rotated {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }

    pub fn display_image(&self, rotated: bool) -> Arc<RenderImage> {
        if !rotated {
            return self.image.clone();
        }
        self.rotated_image
            .get_or_init(|| {
                if let Some((rw, rh, bytes)) =
                    rotate_bgra_90_cw(self.width, self.height, &self.raw_bgra)
                    && let Some(buf) = image::RgbaImage::from_raw(rw, rh, bytes)
                {
                    Arc::new(RenderImage::new([Frame::new(
                        crate::features::isolate_metal_atlas_tile(buf),
                    )]))
                } else {
                    self.image.clone()
                }
            })
            .clone()
    }

    pub fn take_images(mut self) -> Vec<Arc<RenderImage>> {
        let mut images = vec![self.image];
        if let Some(rotated) = self.rotated_image.take()
            && !Arc::ptr_eq(&rotated, &images[0])
        {
            images.push(rotated);
        }
        images
    }

    pub fn render(&self, on_bounds: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
        self.render_rotated(false, on_bounds)
    }

    pub fn render_rotated(
        &self,
        rotated: bool,
        on_bounds: impl FnOnce(Bounds<Pixels>) + 'static,
    ) -> impl IntoElement {
        let image = self.display_image(rotated);
        let (disp_w, disp_h) = self.display_dimensions(rotated);
        let width = f64::from(disp_w);
        let height = f64::from(disp_h);
        canvas(
            move |bounds, window, cx| {
                on_bounds(bounds);
                let contained = ContainedRect::new(
                    bounds.size.width.to_f64(),
                    bounds.size.height.to_f64(),
                    width,
                    height,
                )?;
                let origin = bounds.origin + point(px(contained.x as f32), px(contained.y as f32));
                let clip = Bounds::new(
                    origin,
                    size(
                        px((width * contained.scale) as f32),
                        px((height * contained.scale) as f32),
                    ),
                );
                let image_size = image.size(0);
                let padded_size = size(
                    px((f64::from(image_size.width.0) * contained.scale) as f32),
                    px((f64::from(image_size.height.0) * contained.scale) as f32),
                );
                let mut element = img(gpui::ImageSource::Render(image))
                    .object_fit(ObjectFit::Contain)
                    .w(padded_size.width)
                    .h(padded_size.height)
                    .into_any_element();
                element.prepaint_as_root(
                    origin,
                    padded_size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                Some((element, clip))
            },
            |_, frame, window, cx| {
                if let Some((mut element, bounds)) = frame {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        element.paint(window, cx);
                    });
                }
            },
        )
        .size_full()
    }
}

#[derive(Clone, Copy, Debug)]
struct ContainedRect {
    scale: f64,
    x: f64,
    y: f64,
}

impl ContainedRect {
    fn new(bounds_w: f64, bounds_h: f64, content_w: f64, content_h: f64) -> Option<Self> {
        if [bounds_w, bounds_h, content_w, content_h]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0.0)
        {
            return None;
        }
        let scale = (bounds_w / content_w).min(bounds_h / content_h);
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }
        Some(Self {
            scale,
            x: (bounds_w - content_w * scale) / 2.0,
            y: (bounds_h - content_h * scale) / 2.0,
        })
    }
}

pub fn map_bounds_point_to_normalized(
    click_x: f64,
    click_y: f64,
    bounds_w: f64,
    bounds_h: f64,
    frame_w: f64,
    frame_h: f64,
) -> Option<LiveSurfaceNormalizedPoint> {
    map_bounds_point_to_normalized_with_rotation(
        click_x, click_y, bounds_w, bounds_h, frame_w, frame_h, false,
    )
}

pub fn map_bounds_point_to_normalized_with_rotation(
    click_x: f64,
    click_y: f64,
    bounds_w: f64,
    bounds_h: f64,
    frame_w: f64,
    frame_h: f64,
    rotated: bool,
) -> Option<LiveSurfaceNormalizedPoint> {
    let (disp_w, disp_h) = if rotated {
        (frame_h, frame_w)
    } else {
        (frame_w, frame_h)
    };
    let rect = ContainedRect::new(bounds_w, bounds_h, disp_w, disp_h)?;
    let rel_x = click_x - rect.x;
    let rel_y = click_y - rect.y;
    let render_w = disp_w * rect.scale;
    let render_h = disp_h * rect.scale;
    if !rel_x.is_finite()
        || !rel_y.is_finite()
        || rel_x < 0.0
        || rel_y < 0.0
        || rel_x > render_w
        || rel_y > render_h
    {
        return None;
    }
    let u = (rel_x / render_w).clamp(0.0, 1.0);
    let v = (rel_y / render_h).clamp(0.0, 1.0);
    let (nx, ny) = if rotated {
        (v, (1.0 - u).clamp(0.0, 1.0))
    } else {
        (u, v)
    };
    let point = LiveSurfaceNormalizedPoint { x: nx, y: ny };
    point.validate().ok().map(|()| point)
}

pub fn build_capture_filename(display_name: &str, ext: &str, timestamp_ms: u128) -> String {
    let mut sanitized = String::with_capacity(display_name.len().min(40));
    let mut prev_dash = false;
    for ch in display_name.chars() {
        if sanitized.len() >= 40 {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            sanitized.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            sanitized.push('-');
            prev_dash = true;
        }
    }
    let safe_name = if sanitized.is_empty() {
        "surface"
    } else {
        sanitized.as_str()
    };
    format!("{safe_name}-{timestamp_ms}.{ext}")
}

pub fn map_scroll_delta_with_rotation(delta_x: f64, delta_y: f64, rotated: bool) -> (f64, f64) {
    if rotated {
        (delta_y, -delta_x)
    } else {
        (delta_x, delta_y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::live_surface::LIVE_SURFACE_FRAME_VERSION;
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    #[test]
    fn normalized_mapping_handles_letterbox_edges_and_rejects_outside_or_invalid() {
        let center =
            map_bounds_point_to_normalized(200.0, 150.0, 400.0, 300.0, 800.0, 400.0).unwrap();
        assert!((center.x - 0.5).abs() < 1e-6);
        assert!((center.y - 0.5).abs() < 1e-6);

        let top_left =
            map_bounds_point_to_normalized(125.0, 0.0, 400.0, 300.0, 400.0, 800.0).unwrap();
        assert_eq!(top_left.x, 0.0);
        assert_eq!(top_left.y, 0.0);

        assert_eq!(
            map_bounds_point_to_normalized(40.0, 40.0, 400.0, 300.0, 800.0, 400.0),
            None
        );
        assert_eq!(
            map_bounds_point_to_normalized(f64::NAN, 10.0, 400.0, 300.0, 400.0, 400.0),
            None
        );
        assert_eq!(
            map_bounds_point_to_normalized(10.0, 10.0, 0.0, 300.0, 400.0, 400.0),
            None
        );
    }

    #[test]
    fn png_frame_decodes_to_bgra_on_isolated_atlas_tile() {
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(
                &[10, 20, 30, 255, 40, 50, 60, 255],
                2,
                1,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let header = LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Png,
            rotation_deg: 0,
            generation: 2,
            frame_seq: 9,
            timestamp_ms: 100,
            width: 2,
            height: 1,
        };
        let frame = LiveSurfaceFrame::decode(header, &png).unwrap();
        assert_eq!((frame.width, frame.height), (2, 1));
        assert_eq!(frame.generation, 2);
        assert_eq!(frame.image.size(0).width.0, 1024);
        let bytes = frame.image.as_bytes(0).unwrap();
        assert_eq!(&bytes[..4], &[30, 20, 10, 255]);
        assert_eq!(&bytes[4..8], &[60, 50, 40, 255]);
        assert!(LiveSurfaceFrame::decode(header, &[]).is_err());
    }

    #[test]
    fn rotated_mapping_and_scroll_delta_invert_90_cw_accurately() {
        let top_right = map_bounds_point_to_normalized_with_rotation(
            200.0, 0.0, 200.0, 100.0, 100.0, 200.0, true,
        )
        .unwrap();
        assert!((top_right.x - 0.0).abs() < 1e-6);
        assert!((top_right.y - 0.0).abs() < 1e-6);

        let bottom_right = map_bounds_point_to_normalized_with_rotation(
            200.0, 100.0, 200.0, 100.0, 100.0, 200.0, true,
        )
        .unwrap();
        assert!((bottom_right.x - 1.0).abs() < 1e-6);
        assert!((bottom_right.y - 0.0).abs() < 1e-6);

        let bottom_left = map_bounds_point_to_normalized_with_rotation(
            0.0, 100.0, 200.0, 100.0, 100.0, 200.0, true,
        )
        .unwrap();
        assert!((bottom_left.x - 1.0).abs() < 1e-6);
        assert!((bottom_left.y - 1.0).abs() < 1e-6);

        let top_left = map_bounds_point_to_normalized_with_rotation(
            0.0, 0.0, 200.0, 100.0, 100.0, 200.0, true,
        )
        .unwrap();
        assert!((top_left.x - 0.0).abs() < 1e-6);
        assert!((top_left.y - 1.0).abs() < 1e-6);

        let center = map_bounds_point_to_normalized_with_rotation(
            100.0, 50.0, 200.0, 100.0, 100.0, 200.0, true,
        )
        .unwrap();
        assert!((center.x - 0.5).abs() < 1e-6);
        assert!((center.y - 0.5).abs() < 1e-6);

        assert_eq!(
            map_scroll_delta_with_rotation(12.0, -34.0, false),
            (12.0, -34.0)
        );
        assert_eq!(
            map_scroll_delta_with_rotation(12.0, -34.0, true),
            (-34.0, -12.0)
        );

        let src = [
            1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18,
            255,
        ];
        let (rw, rh, dst) = rotate_bgra_90_cw(2, 3, &src).unwrap();
        assert_eq!((rw, rh), (3, 2));
        assert_eq!(&dst[0..4], &[13, 14, 15, 255]);
        assert_eq!(&dst[4..8], &[7, 8, 9, 255]);
        assert_eq!(&dst[8..12], &[1, 2, 3, 255]);
        assert_eq!(&dst[12..16], &[16, 17, 18, 255]);
        assert_eq!(&dst[16..20], &[10, 11, 12, 255]);
        assert_eq!(&dst[20..24], &[4, 5, 6, 255]);
    }

    #[test]
    fn take_images_returns_original_and_rotated_without_duplicates() {
        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode png");
        let header = LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Png,
            rotation_deg: 0,
            generation: 1,
            frame_seq: 1,
            timestamp_ms: 0,
            width: 2,
            height: 1,
        };

        let unrotated = LiveSurfaceFrame::decode(header.clone(), &png_bytes).expect("decode");
        assert_eq!(unrotated.take_images().len(), 1);

        let rotated = LiveSurfaceFrame::decode(header, &png_bytes).expect("decode");
        let _ = rotated.display_image(true);
        let imgs = rotated.take_images();
        assert_eq!(imgs.len(), 2);
        assert!(!Arc::ptr_eq(&imgs[0], &imgs[1]));
    }

    #[test]
    fn capture_filename_and_bytes_match_web_contract() {
        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(2, 1, image::Rgba([12, 34, 56, 255]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), ImageFormat::Png)
            .expect("encode png");
        let header = LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Png,
            rotation_deg: 0,
            generation: 5,
            frame_seq: 17,
            timestamp_ms: 42,
            width: 2,
            height: 1,
        };
        let frame = LiveSurfaceFrame::decode(header, &png_bytes).expect("decode");
        assert_eq!(frame.codec, LiveSurfaceFrameCodec::Png);
        assert_eq!(frame.capture_extension(), "png");
        assert_eq!(frame.capture_bytes().as_ref(), png_bytes.as_slice());

        assert_eq!(
            build_capture_filename("Pixel 9 Pro!", "png", 12345),
            "Pixel-9-Pro--12345.png"
        );
        assert_eq!(
            build_capture_filename("", "jpg", 67890),
            "surface-67890.jpg"
        );
    }
}
