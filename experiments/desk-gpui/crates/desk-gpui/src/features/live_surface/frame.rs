use std::io::Cursor;
use std::sync::Arc;

use desk_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceFrameCodec, LiveSurfaceFrameHeader,
    LiveSurfaceNormalizedPoint,
};
use gpui::{
    AvailableSpace, Bounds, ContentMask, IntoElement, ObjectFit, Pixels, RenderImage, Styled,
    StyledImage, canvas, img, point, px, size,
};
use image::{Frame, ImageFormat, ImageReader, Limits, RgbaImage};

const ATLAS_SIDE: u32 = 1024;
const MAX_FRAME_SIDE: u32 = 8192;

#[derive(Debug)]
pub struct LiveSurfaceFrame {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub generation: u64,
    pub frame_seq: u64,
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
        let image = Arc::new(RenderImage::new([Frame::new(isolate_metal_atlas_tile(
            pixels,
        ))]));
        Ok(Self {
            image,
            width,
            height,
            generation: header.generation,
            frame_seq: header.frame_seq,
        })
    }

    pub fn render(&self, on_bounds: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
        let image = self.image.clone();
        let width = f64::from(self.width);
        let height = f64::from(self.height);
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

fn isolate_metal_atlas_tile(pixels: RgbaImage) -> RgbaImage {
    let (width, height) = pixels.dimensions();
    let padded_width = width.max(ATLAS_SIDE);
    let padded_height = height.max(ATLAS_SIDE);
    if (width, height) == (padded_width, padded_height) {
        return pixels;
    }
    let mut padded = RgbaImage::new(padded_width, padded_height);
    for (src_row, dst_row) in pixels
        .chunks_exact(width as usize * 4)
        .zip(padded.chunks_exact_mut(padded_width as usize * 4))
    {
        dst_row[..src_row.len()].copy_from_slice(src_row);
    }
    padded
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
    let rect = ContainedRect::new(bounds_w, bounds_h, frame_w, frame_h)?;
    let rel_x = click_x - rect.x;
    let rel_y = click_y - rect.y;
    let render_w = frame_w * rect.scale;
    let render_h = frame_h * rect.scale;
    if !rel_x.is_finite()
        || !rel_y.is_finite()
        || rel_x < 0.0
        || rel_y < 0.0
        || rel_x > render_w
        || rel_y > render_h
    {
        return None;
    }
    let nx = (rel_x / render_w).clamp(0.0, 1.0);
    let ny = (rel_y / render_h).clamp(0.0, 1.0);
    let point = LiveSurfaceNormalizedPoint { x: nx, y: ny };
    point.validate().ok().map(|()| point)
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
        assert_eq!(frame.frame_seq, 9);
        assert_eq!(frame.image.size(0).width.0, 1024);
        let bytes = frame.image.as_bytes(0).unwrap();
        assert_eq!(&bytes[..4], &[30, 20, 10, 255]);
        assert_eq!(&bytes[4..8], &[60, 50, 40, 255]);
        assert!(LiveSurfaceFrame::decode(header, &[]).is_err());
    }
}
