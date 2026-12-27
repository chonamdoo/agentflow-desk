use std::io::Cursor;
use std::sync::Arc;

use gpui::{
    AvailableSpace, Bounds, ContentMask, IntoElement, ObjectFit, Pixels, RenderImage, Styled,
    StyledImage, canvas, img, point, px, size,
};
use image::{Frame, ImageFormat, ImageReader, Limits, RgbaImage};

const ATLAS_SIDE: u32 = 1024;
const MAX_FRAME_SIDE: u32 = 8192;

#[derive(Debug)]
pub struct BrowserFrame {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub png: Arc<[u8]>,
}

impl BrowserFrame {
    pub fn decode(png: Vec<u8>) -> image::ImageResult<Self> {
        let mut reader = ImageReader::with_format(Cursor::new(&png), ImageFormat::Png);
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
            png: png.into(),
        })
    }

    pub fn render(&self, on_bounds: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
        let image = self.image.clone();
        let width = f64::from(self.width);
        let height = f64::from(self.height);
        canvas(
            move |bounds, window, cx| {
                on_bounds(bounds);
                let contained = ContainedFrame::new(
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

struct ContainedFrame {
    scale: f64,
    x: f64,
    y: f64,
}

impl ContainedFrame {
    fn new(bounds_w: f64, bounds_h: f64, vp_w: f64, vp_h: f64) -> Option<Self> {
        if [bounds_w, bounds_h, vp_w, vp_h]
            .iter()
            .any(|dimension| !dimension.is_finite() || *dimension <= 0.0)
        {
            return None;
        }
        let scale = (bounds_w / vp_w).min(bounds_h / vp_h);
        if !scale.is_finite() || scale == 0.0 {
            return None;
        }
        Some(Self {
            scale,
            x: (bounds_w - vp_w * scale) / 2.0,
            y: (bounds_h - vp_h * scale) / 2.0,
        })
    }
}

pub fn map_canvas_point_to_viewport(
    click_x: f64,
    click_y: f64,
    bounds_w: f64,
    bounds_h: f64,
    vp_w: f64,
    vp_h: f64,
) -> Option<(f64, f64)> {
    let frame = ContainedFrame::new(bounds_w, bounds_h, vp_w, vp_h)?;
    let x = (click_x - frame.x) / frame.scale;
    let y = (click_y - frame.y) / frame.scale;
    ((0.0..vp_w).contains(&x) && (0.0..vp_h).contains(&y)).then_some((x, y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

    #[test]
    fn contain_maps_letterbox_and_pillarbox() {
        assert_eq!(
            map_canvas_point_to_viewport(200.0, 150.0, 400.0, 300.0, 800.0, 400.0),
            Some((400.0, 200.0))
        );
        assert_eq!(
            map_canvas_point_to_viewport(40.0, 49.0, 400.0, 300.0, 800.0, 400.0),
            None
        );
        assert_eq!(
            map_canvas_point_to_viewport(125.0, 0.0, 400.0, 300.0, 400.0, 800.0),
            Some((0.0, 0.0))
        );
        assert_eq!(
            map_canvas_point_to_viewport(275.0, 150.0, 400.0, 300.0, 400.0, 800.0),
            None
        );
    }

    #[test]
    fn contain_rejects_invalid_bounds_and_out_of_frame_clicks() {
        for (x, y, w, h) in [
            (-1.0, 0.0, 400.0, 400.0),
            (0.0, 400.0, 400.0, 400.0),
            (f64::NAN, 4.0, 400.0, 400.0),
            (1.0, 1.0, f64::INFINITY, 400.0),
            (1.0, 1.0, 400.0, 0.0),
        ] {
            assert_eq!(map_canvas_point_to_viewport(x, y, w, h, 400.0, 400.0), None);
        }
    }

    #[test]
    fn png_is_decoded_to_bgra_on_a_full_atlas_tile() {
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(
                &[1, 2, 3, 255, 4, 5, 6, 255],
                1,
                2,
                ExtendedColorType::Rgba8,
            )
            .unwrap();
        let frame = BrowserFrame::decode(png).unwrap();
        assert_eq!((frame.width, frame.height), (1, 2));
        assert_eq!(frame.image.size(0).width.0, 1024);
        assert_eq!(frame.image.size(0).height.0, 1024);
        let pixels = frame.image.as_bytes(0).unwrap();
        assert_eq!(&pixels[..4], &[3, 2, 1, 255]);
        assert_eq!(&pixels[4096..4100], &[6, 5, 4, 255]);
        assert!(BrowserFrame::decode(vec![0]).is_err());
    }
}
