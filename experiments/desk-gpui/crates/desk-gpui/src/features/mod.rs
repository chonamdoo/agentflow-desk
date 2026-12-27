pub mod live_surface;
pub mod qa;
pub mod workflows;

const METAL_ATLAS_SIDE: u32 = 1024;

pub(crate) fn isolate_metal_atlas_tile(pixels: image::RgbaImage) -> image::RgbaImage {
    let (width, height) = pixels.dimensions();
    let padded_width = width.max(METAL_ATLAS_SIDE);
    let padded_height = height.max(METAL_ATLAS_SIDE);
    if (width, height) == (padded_width, padded_height) {
        return pixels;
    }
    let mut padded = image::RgbaImage::new(padded_width, padded_height);
    for (src_row, dst_row) in pixels
        .chunks_exact(width as usize * 4)
        .zip(padded.chunks_exact_mut(padded_width as usize * 4))
    {
        dst_row[..src_row.len()].copy_from_slice(src_row);
    }
    padded
}
