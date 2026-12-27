use super::policy::PNG_MAGIC;
use super::{QaError, QaResult};

const MAX_IMAGE_DIM: u32 = 8192;
const MAX_IMAGE_PIXELS: usize = 32_000_000;
const MAX_INFLATE_BYTES: usize = 128 * 1024 * 1024;
const MAX_CODE_BITS: usize = 15;

pub(crate) const DEFAULT_PIXEL_THRESHOLD: u8 = 16;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PixelDiff {
    pub pixel_change_ratio: f64,
    pub changed_pixels: u64,
    pub total_pixels: u64,
    pub dimensions_changed: bool,
    pub baseline_width: u32,
    pub baseline_height: u32,
    pub current_width: u32,
    pub current_height: u32,
}

#[derive(Debug, Clone)]
pub struct DecodedPng {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub(crate) fn compare_pngs(
    baseline_png: &[u8],
    current_png: &[u8],
    channel_threshold: u8,
) -> QaResult<PixelDiff> {
    let base = decode_png(baseline_png)?;
    let curr = decode_png(current_png)?;
    if base.width != curr.width || base.height != curr.height {
        let base_pixels = u64::from(base.width).saturating_mul(u64::from(base.height));
        let curr_pixels = u64::from(curr.width).saturating_mul(u64::from(curr.height));
        let total = base_pixels.max(curr_pixels);
        return Ok(PixelDiff {
            pixel_change_ratio: if total == 0 { 0.0 } else { 1.0 },
            changed_pixels: total,
            total_pixels: total,
            dimensions_changed: true,
            baseline_width: base.width,
            baseline_height: base.height,
            current_width: curr.width,
            current_height: curr.height,
        });
    }
    let total_pixels = u64::from(base.width).saturating_mul(u64::from(base.height));
    let mut changed_pixels = 0u64;
    for (b_px, c_px) in base
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(curr.rgba.as_chunks::<4>().0)
    {
        let dr = b_px[0].abs_diff(c_px[0]);
        let dg = b_px[1].abs_diff(c_px[1]);
        let db = b_px[2].abs_diff(c_px[2]);
        let da = b_px[3].abs_diff(c_px[3]);
        if dr > channel_threshold
            || dg > channel_threshold
            || db > channel_threshold
            || da > channel_threshold
        {
            changed_pixels = changed_pixels.saturating_add(1);
        }
    }
    let ratio = if total_pixels == 0 {
        0.0
    } else {
        (changed_pixels as f64) / (total_pixels as f64)
    };
    Ok(PixelDiff {
        pixel_change_ratio: ratio,
        changed_pixels,
        total_pixels,
        dimensions_changed: false,
        baseline_width: base.width,
        baseline_height: base.height,
        current_width: curr.width,
        current_height: curr.height,
    })
}

pub fn decode_png(bytes: &[u8]) -> QaResult<DecodedPng> {
    if !bytes.starts_with(PNG_MAGIC) {
        return Err(QaError::browser("Invalid PNG signature"));
    }
    let mut cursor = PNG_MAGIC.len();
    let mut width = 0u32;
    let mut height = 0u32;
    let mut color_type = 0u8;
    let mut saw_ihdr = false;
    let mut saw_iend = false;
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut idat = Vec::new();

    while cursor + 12 <= bytes.len() {
        let chunk_len = u32::from_be_bytes([
            bytes[cursor],
            bytes[cursor + 1],
            bytes[cursor + 2],
            bytes[cursor + 3],
        ]) as usize;
        let chunk_type = &bytes[cursor + 4..cursor + 8];
        let data_start = cursor + 8;
        let Some(data_end) = data_start.checked_add(chunk_len) else {
            return Err(QaError::browser("PNG chunk length overflow"));
        };
        let Some(next_cursor) = data_end.checked_add(4) else {
            return Err(QaError::browser("PNG chunk boundary overflow"));
        };
        if next_cursor > bytes.len() {
            return Err(QaError::browser("Truncated PNG chunk"));
        }
        let data = &bytes[data_start..data_end];
        match chunk_type {
            b"IHDR" => {
                if data.len() != 13 {
                    return Err(QaError::browser("Invalid PNG IHDR chunk"));
                }
                width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                let bit_depth = data[8];
                color_type = data[9];
                let compression = data[10];
                let filter = data[11];
                let interlace = data[12];
                if width == 0
                    || height == 0
                    || width > MAX_IMAGE_DIM
                    || height > MAX_IMAGE_DIM
                    || (width as usize).saturating_mul(height as usize) > MAX_IMAGE_PIXELS
                {
                    return Err(QaError::browser("PNG dimensions out of bounds"));
                }
                if bit_depth != 8 || compression != 0 || filter != 0 || interlace != 0 {
                    return Err(QaError::browser("Unsupported PNG encoding parameters"));
                }
                saw_ihdr = true;
            }
            b"PLTE" => {
                if !data.len().is_multiple_of(3) {
                    return Err(QaError::browser("Invalid PNG palette chunk"));
                }
                palette = data
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| [c[0], c[1], c[2]])
                    .collect();
            }
            b"IDAT" => {
                if idat.len().saturating_add(data.len()) > MAX_INFLATE_BYTES {
                    return Err(QaError::browser("PNG IDAT exceeds size limit"));
                }
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                saw_iend = true;
                break;
            }
            _ => {}
        }
        cursor = next_cursor;
    }

    if !saw_ihdr || !saw_iend || idat.is_empty() {
        return Err(QaError::browser("Incomplete PNG stream"));
    }

    let bpp = match color_type {
        0 | 3 => 1usize,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => return Err(QaError::browser("Unsupported PNG color type")),
    };
    let stride = (width as usize)
        .checked_mul(bpp)
        .ok_or_else(|| QaError::browser("PNG stride overflow"))?;
    let expected_raw = (stride + 1)
        .checked_mul(height as usize)
        .ok_or_else(|| QaError::browser("PNG raw buffer overflow"))?;
    let raw = inflate_zlib(&idat, expected_raw)?;
    if raw.len() < expected_raw {
        return Err(QaError::browser("Decompressed PNG stream is truncated"));
    }

    let mut prev_row = vec![0u8; stride];
    let mut cur_row = vec![0u8; stride];
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);

    for row_idx in 0..(height as usize) {
        let row_offset = row_idx * (stride + 1);
        let filter_type = raw[row_offset];
        let filtered = &raw[row_offset + 1..row_offset + 1 + stride];
        unfilter_scanline(filter_type, filtered, &prev_row, &mut cur_row, bpp)?;
        expand_row_to_rgba(color_type, &cur_row, &palette, &mut rgba)?;
        prev_row.copy_from_slice(&cur_row);
    }

    Ok(DecodedPng {
        width,
        height,
        rgba,
    })
}

fn unfilter_scanline(
    filter_type: u8,
    src: &[u8],
    prev: &[u8],
    dst: &mut [u8],
    bpp: usize,
) -> QaResult<()> {
    match filter_type {
        0 => dst.copy_from_slice(src),
        1 => {
            for i in 0..src.len() {
                let left = if i >= bpp { dst[i - bpp] } else { 0 };
                dst[i] = src[i].wrapping_add(left);
            }
        }
        2 => {
            for i in 0..src.len() {
                dst[i] = src[i].wrapping_add(prev[i]);
            }
        }
        3 => {
            for i in 0..src.len() {
                let left = if i >= bpp { u16::from(dst[i - bpp]) } else { 0 };
                let up = u16::from(prev[i]);
                dst[i] = src[i].wrapping_add(((left + up) / 2) as u8);
            }
        }
        4 => {
            for i in 0..src.len() {
                let left = if i >= bpp { dst[i - bpp] } else { 0 };
                let up = prev[i];
                let up_left = if i >= bpp { prev[i - bpp] } else { 0 };
                dst[i] = src[i].wrapping_add(paeth_predictor(left, up, up_left));
            }
        }
        _ => return Err(QaError::browser("Invalid PNG scanline filter type")),
    }
    Ok(())
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let ai = i32::from(a);
    let bi = i32::from(b);
    let ci = i32::from(c);
    let p = ai + bi - ci;
    let pa = (p - ai).abs();
    let pb = (p - bi).abs();
    let pc = (p - ci).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn expand_row_to_rgba(
    color_type: u8,
    row: &[u8],
    palette: &[[u8; 3]],
    out: &mut Vec<u8>,
) -> QaResult<()> {
    match color_type {
        0 => {
            for &g in row {
                out.extend_from_slice(&[g, g, g, 255]);
            }
        }
        2 => {
            for px in row.as_chunks::<3>().0 {
                out.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        3 => {
            for &idx in row {
                let color = palette
                    .get(usize::from(idx))
                    .ok_or_else(|| QaError::browser("PNG palette index out of range"))?;
                out.extend_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
        4 => {
            for px in row.as_chunks::<2>().0 {
                out.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
        }
        6 => out.extend_from_slice(row),
        _ => return Err(QaError::browser("Unsupported PNG color type")),
    }
    Ok(())
}

fn inflate_zlib(data: &[u8], max_out: usize) -> QaResult<Vec<u8>> {
    if data.len() < 6 {
        return Err(QaError::browser("Truncated zlib stream"));
    }
    let cmf = data[0];
    let flg = data[1];
    if (cmf & 0x0F) != 8 || (u16::from(cmf) * 256 + u16::from(flg)) % 31 != 0 {
        return Err(QaError::browser("Invalid zlib header"));
    }
    let mut start = 2usize;
    if (flg & 0x20) != 0 {
        start += 4;
    }
    if start + 4 > data.len() {
        return Err(QaError::browser("Truncated zlib payload"));
    }
    inflate_raw_deflate(&data[start..data.len() - 4], max_out)
}

pub fn inflate_raw_deflate(data: &[u8], max_out: usize) -> QaResult<Vec<u8>> {
    let limit = max_out.min(MAX_INFLATE_BYTES);
    let mut reader = BitReader::new(data);
    let mut out = Vec::with_capacity(limit.min(65536));

    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => inflate_stored(&mut reader, &mut out, limit)?,
            1 => {
                let (lit_table, dist_table) = fixed_huffman_tables()?;
                inflate_huffman(&mut reader, &lit_table, &dist_table, &mut out, limit)?;
            }
            2 => {
                let (lit_table, dist_table) = read_dynamic_tables(&mut reader)?;
                inflate_huffman(&mut reader, &lit_table, &dist_table, &mut out, limit)?;
            }
            _ => return Err(QaError::browser("Invalid deflate block type")),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok(out)
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, needed: u8) -> QaResult<()> {
        while self.bit_count < needed {
            let Some(&next) = self.data.get(self.byte_pos) else {
                return Err(QaError::browser("Unexpected end of deflate bitstream"));
            };
            self.byte_pos += 1;
            self.bit_buf |= u64::from(next) << self.bit_count;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, count: u8) -> QaResult<u32> {
        if count == 0 {
            return Ok(0);
        }
        self.ensure_bits(count)?;
        let mask = (1u64 << count) - 1;
        let val = (self.bit_buf & mask) as u32;
        self.bit_buf >>= count;
        self.bit_count -= count;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let discard = self.bit_count % 8;
        self.bit_buf >>= discard;
        self.bit_count -= discard;
    }

    fn read_aligned_u16(&mut self) -> QaResult<u16> {
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffmanTable {
    counts: [u16; MAX_CODE_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTable {
    fn from_lengths(lengths: &[u8]) -> QaResult<Self> {
        let mut counts = [0u16; MAX_CODE_BITS + 1];
        for &len in lengths {
            let bits = usize::from(len);
            if bits > MAX_CODE_BITS {
                return Err(QaError::browser("Huffman code length exceeds limit"));
            }
            if bits > 0 {
                counts[bits] = counts[bits].saturating_add(1);
            }
        }
        let mut offsets = [0usize; MAX_CODE_BITS + 1];
        let mut total = 0usize;
        for bits in 1..=MAX_CODE_BITS {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }
        let mut symbols = vec![0u16; total];
        for (sym, &len) in lengths.iter().enumerate() {
            let bits = usize::from(len);
            if bits > 0 {
                symbols[offsets[bits]] = sym as u16;
                offsets[bits] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> QaResult<u16> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0usize;
        for bits in 1..=MAX_CODE_BITS {
            code |= reader.read_bits(1)? as i32;
            let count = i32::from(self.counts[bits]);
            if code - count < first {
                let offset = (code - first) as usize;
                return self
                    .symbols
                    .get(index + offset)
                    .copied()
                    .ok_or_else(|| QaError::browser("Invalid Huffman symbol index"));
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(QaError::browser("Invalid Huffman code in deflate stream"))
    }
}

fn fixed_huffman_tables() -> QaResult<(HuffmanTable, HuffmanTable)> {
    let mut lit_lengths = [0u8; 288];
    lit_lengths[0..144].fill(8);
    lit_lengths[144..256].fill(9);
    lit_lengths[256..280].fill(7);
    lit_lengths[280..288].fill(8);
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTable::from_lengths(&lit_lengths)?,
        HuffmanTable::from_lengths(&dist_lengths)?,
    ))
}

fn read_dynamic_tables(reader: &mut BitReader<'_>) -> QaResult<(HuffmanTable, HuffmanTable)> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = (reader.read_bits(5)? as usize) + 257;
    let hdist = (reader.read_bits(5)? as usize) + 1;
    let hclen = (reader.read_bits(4)? as usize) + 4;
    if hlit > 286 || hdist > 30 {
        return Err(QaError::browser("Dynamic Huffman header out of bounds"));
    }
    let mut code_lengths = [0u8; 19];
    for i in 0..hclen {
        code_lengths[ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let code_table = HuffmanTable::from_lengths(&code_lengths)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = code_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths
                    .last()
                    .ok_or_else(|| QaError::browser("Invalid repeat code in Huffman table"))?;
                let repeat = (reader.read_bits(2)? as usize) + 3;
                if lengths.len() + repeat > total {
                    return Err(QaError::browser("Huffman length repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = (reader.read_bits(3)? as usize) + 3;
                if lengths.len() + repeat > total {
                    return Err(QaError::browser("Huffman zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = (reader.read_bits(7)? as usize) + 11;
                if lengths.len() + repeat > total {
                    return Err(QaError::browser("Huffman long zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(QaError::browser("Unknown Huffman length symbol")),
        }
    }
    let lit_table = HuffmanTable::from_lengths(&lengths[..hlit])?;
    let dist_table = HuffmanTable::from_lengths(&lengths[hlit..])?;
    Ok((lit_table, dist_table))
}

fn inflate_stored(reader: &mut BitReader<'_>, out: &mut Vec<u8>, limit: usize) -> QaResult<()> {
    reader.align_byte();
    let len = reader.read_aligned_u16()?;
    let nlen = reader.read_aligned_u16()?;
    if len != !nlen {
        return Err(QaError::browser("Corrupt deflate stored block length"));
    }
    let len = usize::from(len);
    if out.len().saturating_add(len) > limit {
        return Err(QaError::browser("Decompressed PNG exceeds expected size"));
    }
    for _ in 0..len {
        out.push(reader.read_bits(8)? as u8);
    }
    Ok(())
}

fn inflate_huffman(
    reader: &mut BitReader<'_>,
    lit_table: &HuffmanTable,
    dist_table: &HuffmanTable,
    out: &mut Vec<u8>,
    limit: usize,
) -> QaResult<()> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    loop {
        let sym = lit_table.decode(reader)?;
        if sym < 256 {
            if out.len() >= limit {
                return Err(QaError::browser("Decompressed PNG exceeds expected size"));
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let len_idx = usize::from(sym)
                .checked_sub(257)
                .filter(|&i| i < LEN_BASE.len())
                .ok_or_else(|| QaError::browser("Invalid deflate length symbol"))?;
            let length = LEN_BASE[len_idx] + (reader.read_bits(LEN_EXTRA[len_idx])? as usize);
            let dist_sym = usize::from(dist_table.decode(reader)?);
            if dist_sym >= DIST_BASE.len() {
                return Err(QaError::browser("Invalid deflate distance symbol"));
            }
            let distance = DIST_BASE[dist_sym] + (reader.read_bits(DIST_EXTRA[dist_sym])? as usize);
            if distance == 0 || distance > out.len() {
                return Err(QaError::browser("Invalid deflate back-reference distance"));
            }
            if out.len().saturating_add(length) > limit {
                return Err(QaError::browser("Decompressed PNG exceeds expected size"));
            }
            for _ in 0..length {
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
    }
}

pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn png_adler32(bytes: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn png_push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(kind);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

pub fn encode_rgba_png_bytes(width: u32, height: u32, rgba: &[u8]) -> QaResult<Vec<u8>> {
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| QaError::browser("PNG row stride overflow"))?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| QaError::browser("PNG buffer size overflow"))?;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err(QaError::browser("Invalid RGBA dimensions for PNG encoding"));
    }
    let mut raw = Vec::with_capacity((row_bytes + 1) * (height as usize));
    for row in rgba.chunks_exact(row_bytes) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut zlib = vec![0x78, 0x01];
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk = &raw[offset..(offset + 65535).min(raw.len())];
        offset += chunk.len();
        let final_flag = u8::from(offset == raw.len());
        zlib.push(final_flag);
        let len = chunk.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    zlib.extend_from_slice(&png_adler32(&raw).to_be_bytes());

    let mut png = PNG_MAGIC.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_push_chunk(&mut png, b"IHDR", &ihdr);
    png_push_chunk(&mut png, b"IDAT", &zlib);
    png_push_chunk(&mut png, b"IEND", &[]);
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    fn adler32(bytes: &[u8]) -> u32 {
        let mut s1 = 1u32;
        let mut s2 = 0u32;
        for &b in bytes {
            s1 = (s1 + u32::from(b)) % 65521;
            s2 = (s2 + s1) % 65521;
        }
        (s2 << 16) | s1
    }

    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let mut crc_buf = Vec::with_capacity(4 + data.len());
        crc_buf.extend_from_slice(kind);
        crc_buf.extend_from_slice(data);
        out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
    }

    fn encode_rgba_png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0);
            for x in 0..width as usize {
                raw.extend_from_slice(&pixels[y * width as usize + x]);
            }
        }
        let mut zlib = vec![0x78, 0x01];
        let mut offset = 0usize;
        while offset < raw.len() {
            let chunk = &raw[offset..(offset + 65535).min(raw.len())];
            offset += chunk.len();
            let final_flag = u8::from(offset == raw.len());
            zlib.push(final_flag);
            let len = chunk.len() as u16;
            zlib.extend_from_slice(&len.to_le_bytes());
            zlib.extend_from_slice(&(!len).to_le_bytes());
            zlib.extend_from_slice(chunk);
        }
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

        let mut png = PNG_MAGIC.to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        push_chunk(&mut png, b"IHDR", &ihdr);
        push_chunk(&mut png, b"IDAT", &zlib);
        push_chunk(&mut png, b"IEND", &[]);
        png
    }

    #[test]
    fn identical_and_thresholded_png_pixels_report_exact_change_ratio() {
        let base_pixels = [
            [10, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
        ];
        let slight_noise = [
            [20, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
        ];
        let one_changed = [
            [200, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
            [10, 20, 30, 255],
        ];

        let base = encode_rgba_png(2, 2, &base_pixels);
        let noise = encode_rgba_png(2, 2, &slight_noise);
        let changed = encode_rgba_png(2, 2, &one_changed);

        let same = compare_pngs(&base, &noise, DEFAULT_PIXEL_THRESHOLD).unwrap();
        assert_eq!(same.changed_pixels, 0);
        assert_eq!(same.total_pixels, 4);
        assert_eq!(same.pixel_change_ratio, 0.0);
        assert!(!same.dimensions_changed);

        let diff = compare_pngs(&base, &changed, DEFAULT_PIXEL_THRESHOLD).unwrap();
        assert_eq!(diff.changed_pixels, 1);
        assert_eq!(diff.total_pixels, 4);
        assert!((diff.pixel_change_ratio - 0.25).abs() < 1e-9);
        assert!(!diff.dimensions_changed);
    }

    #[test]
    fn dimension_change_and_huffman_png_decode_cleanly() {
        let small = encode_rgba_png(1, 1, &[[1, 2, 3, 255]]);
        let larger = encode_rgba_png(2, 1, &[[1, 2, 3, 255], [4, 5, 6, 255]]);
        let diff = compare_pngs(&small, &larger, DEFAULT_PIXEL_THRESHOLD).unwrap();
        assert!(diff.dimensions_changed);
        assert_eq!(diff.pixel_change_ratio, 1.0);
        assert_eq!(diff.total_pixels, 2);

        let fixed_huffman_1x1 = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x04\x00\x00\x00\xb5\x1c\x0c\x02\x00\x00\x00\x0bIDATx\xda\x63\xfc\xff\x1f\x00\x03\x03\x02\x00\xef\x97\xdd\x97\x00\x00\x00\x00IEND\xaeB\x60\x82";
        let self_diff = compare_pngs(
            fixed_huffman_1x1,
            fixed_huffman_1x1,
            DEFAULT_PIXEL_THRESHOLD,
        )
        .unwrap();
        assert_eq!(self_diff.changed_pixels, 0);
        assert_eq!(self_diff.total_pixels, 1);
    }

    #[test]
    fn opacity_only_alpha_change_is_detected() {
        let opaque = encode_rgba_png(1, 1, &[[10, 20, 30, 255]]);
        let translucent = encode_rgba_png(1, 1, &[[10, 20, 30, 120]]);
        let diff = compare_pngs(&opaque, &translucent, DEFAULT_PIXEL_THRESHOLD).unwrap();
        assert_eq!(diff.changed_pixels, 1);
        assert_eq!(diff.total_pixels, 1);
        assert_eq!(diff.pixel_change_ratio, 1.0);
    }

    struct BitWriter {
        bytes: Vec<u8>,
        cur: u8,
        used: u8,
    }

    impl BitWriter {
        pub fn new() -> Self {
            Self {
                bytes: Vec::new(),
                cur: 0,
                used: 0,
            }
        }

        fn push_lsb(&mut self, value: u32, bits: u8) {
            for i in 0..bits {
                let bit = ((value >> i) & 1) as u8;
                self.cur |= bit << self.used;
                self.used += 1;
                if self.used == 8 {
                    self.bytes.push(self.cur);
                    self.cur = 0;
                    self.used = 0;
                }
            }
        }

        fn push_msb(&mut self, value: u32, bits: u8) {
            for i in (0..bits).rev() {
                let bit = ((value >> i) & 1) as u8;
                self.cur |= bit << self.used;
                self.used += 1;
                if self.used == 8 {
                    self.bytes.push(self.cur);
                    self.cur = 0;
                    self.used = 0;
                }
            }
        }

        pub fn finish(mut self) -> Vec<u8> {
            if self.used > 0 {
                self.bytes.push(self.cur);
            }
            self.bytes
        }
    }

    fn build_raw_png(
        width: u32,
        height: u32,
        color_type: u8,
        plte: Option<&[u8]>,
        idat: &[u8],
    ) -> Vec<u8> {
        let mut png = PNG_MAGIC.to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]);
        push_chunk(&mut png, b"IHDR", &ihdr);
        if let Some(palette) = plte {
            push_chunk(&mut png, b"PLTE", palette);
        }
        push_chunk(&mut png, b"IDAT", idat);
        push_chunk(&mut png, b"IEND", &[]);
        png
    }

    fn wrap_zlib(deflate: &[u8]) -> Vec<u8> {
        let mut out = vec![0x78, 0x01];
        out.extend_from_slice(deflate);
        out.extend_from_slice(&[0, 0, 0, 1]);
        out
    }

    #[test]
    fn rejects_oversized_dimensions_and_pixel_count() {
        let valid = encode_rgba_png(1, 1, &[[0, 0, 0, 255]]);
        let too_wide = build_raw_png(MAX_IMAGE_DIM + 1, 1, 6, None, &[0x78, 0x01, 0, 0, 0, 1]);
        let err_wide = compare_pngs(&too_wide, &valid, DEFAULT_PIXEL_THRESHOLD).unwrap_err();
        assert!(err_wide.message.contains("dimensions out of bounds"));

        let too_many_pixels = build_raw_png(8000, 8000, 6, None, &[0x78, 0x01, 0, 0, 0, 1]);
        let err_pixels =
            compare_pngs(&too_many_pixels, &valid, DEFAULT_PIXEL_THRESHOLD).unwrap_err();
        assert!(err_pixels.message.contains("dimensions out of bounds"));
    }

    #[test]
    fn rejects_zlib_decompression_bomb() {
        let valid = encode_rgba_png(1, 1, &[[0, 0, 0, 255]]);
        let mut bw = BitWriter::new();
        bw.push_lsb(1, 1);
        bw.push_lsb(1, 2);
        bw.push_msb(48, 8);
        for _ in 0..8 {
            bw.push_msb(197, 8);
            bw.push_msb(0, 5);
        }
        bw.push_msb(0, 7);
        let zlib = wrap_zlib(&bw.finish());
        let bomb = build_raw_png(1, 1, 6, None, &zlib);
        let err = compare_pngs(&bomb, &valid, DEFAULT_PIXEL_THRESHOLD).unwrap_err();
        assert!(err.message.contains("exceeds expected size"));
    }

    #[test]
    fn rejects_truncated_idat_stream() {
        let valid = encode_rgba_png(1, 1, &[[0, 0, 0, 255]]);
        let truncated_zlib = vec![
            0x78, 0x01, 0x01, 0x14, 0x00, 0xEB, 0xFF, 0x00, 0x00, 0x00, 0x01,
        ];
        let broken = build_raw_png(2, 2, 6, None, &truncated_zlib);
        assert!(compare_pngs(&broken, &valid, DEFAULT_PIXEL_THRESHOLD).is_err());
    }

    #[test]
    fn rejects_out_of_range_back_reference_distance() {
        let valid = encode_rgba_png(1, 1, &[[0, 0, 0, 255]]);
        let mut bw = BitWriter::new();
        bw.push_lsb(1, 1);
        bw.push_lsb(1, 2);
        bw.push_msb(48, 8);
        bw.push_msb(1, 7);
        bw.push_msb(4, 5);
        bw.push_lsb(0, 1);
        bw.push_msb(0, 7);
        let zlib = wrap_zlib(&bw.finish());
        let bad_dist = build_raw_png(1, 1, 6, None, &zlib);
        let err = compare_pngs(&bad_dist, &valid, DEFAULT_PIXEL_THRESHOLD).unwrap_err();
        assert!(err.message.contains("back-reference distance"));
    }

    #[test]
    fn rejects_out_of_range_palette_index() {
        let valid = encode_rgba_png(1, 1, &[[0, 0, 0, 255]]);
        let raw = [0u8, 5u8];
        let mut zlib = vec![0x78, 0x01, 0x01];
        let len = raw.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler32(&raw).to_be_bytes());
        let bad_palette = build_raw_png(1, 1, 3, Some(&[10, 20, 30]), &zlib);
        let err = compare_pngs(&bad_palette, &valid, DEFAULT_PIXEL_THRESHOLD).unwrap_err();
        assert!(err.message.contains("palette index out of range"));
    }
}
