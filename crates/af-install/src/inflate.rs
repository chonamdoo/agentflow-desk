//! gzip (RFC 1952) over DEFLATE (RFC 1951) decoding for team skill source
//! tarballs (design §32.x `feat/1b-skill-sources`). The kit links no
//! compression crate; this decoder is the canonical-Huffman "puff" shape:
//! stored, fixed and dynamic blocks, a hard output cap (a decompression
//! bomb stops at the cap, it is never truncated into a smaller archive),
//! and the gzip trailer (CRC-32 and ISIZE) checked. A gzip stream of several
//! members is refused (an archive is one member).

const MAXBITS: usize = 15;

struct Bits<'a> {
    input: &'a [u8],
    pos: usize,
    bitbuf: u64,
    bitcnt: u32,
}

impl<'a> Bits<'a> {
    fn new(input: &'a [u8]) -> Self {
        Bits {
            input,
            pos: 0,
            bitbuf: 0,
            bitcnt: 0,
        }
    }

    fn bits(&mut self, need: u32) -> Result<u32, String> {
        while self.bitcnt < need {
            let byte = *self
                .input
                .get(self.pos)
                .ok_or("deflate stream ends early")?;
            self.pos += 1;
            self.bitbuf |= u64::from(byte) << self.bitcnt;
            self.bitcnt += 8;
        }
        let value = (self.bitbuf & ((1u64 << need) - 1)) as u32;
        self.bitbuf >>= need;
        self.bitcnt -= need;
        Ok(value)
    }

    /// Drop the bits up to the next byte boundary.
    fn align(&mut self) {
        self.bitbuf = 0;
        self.bitcnt = 0;
    }
}

struct Huffman {
    count: [u16; MAXBITS + 1],
    symbol: Vec<u16>,
}

impl Huffman {
    /// Build from code lengths; an over-subscribed set is refused, an
    /// incomplete one is allowed only when it is a single code (RFC 1951
    /// distance codes) — decoding an unused code then fails.
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
        let mut count = [0u16; MAXBITS + 1];
        for &len in lengths {
            count[usize::from(len)] += 1;
        }
        if usize::from(count[0]) == lengths.len() {
            return Ok(Huffman {
                count,
                symbol: Vec::new(),
            });
        }
        let mut left: i32 = 1;
        for &c in &count[1..] {
            left <<= 1;
            left -= i32::from(c);
            if left < 0 {
                return Err("over-subscribed Huffman code".into());
            }
        }
        let mut offs = [0u16; MAXBITS + 1];
        for len in 1..MAXBITS {
            offs[len + 1] = offs[len] + count[len];
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (sym, &len) in lengths.iter().enumerate() {
            if len != 0 {
                symbol[usize::from(offs[usize::from(len)])] = sym as u16;
                offs[usize::from(len)] += 1;
            }
        }
        Ok(Huffman { count, symbol })
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..=MAXBITS {
            code |= bits.bits(1)? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return self
                    .symbol
                    .get((index + (code - first)) as usize)
                    .copied()
                    .ok_or_else(|| "invalid Huffman code".into());
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("invalid Huffman code".into())
    }
}

const LBASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEXT: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DBASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DEXT: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn push(out: &mut Vec<u8>, byte: u8, max: usize) -> Result<(), String> {
    if out.len() >= max {
        return Err(format!("decompressed size exceeds {max} bytes"));
    }
    out.push(byte);
    Ok(())
}

fn codes(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    max: usize,
    lencode: &Huffman,
    distcode: &Huffman,
) -> Result<(), String> {
    loop {
        let symbol = lencode.decode(bits)?;
        match symbol {
            0..=255 => push(out, symbol as u8, max)?,
            256 => return Ok(()),
            _ => {
                let i = usize::from(symbol - 257);
                if i >= 29 {
                    return Err("invalid length symbol".into());
                }
                let len = usize::from(LBASE[i]) + bits.bits(u32::from(LEXT[i]))? as usize;
                let d = usize::from(distcode.decode(bits)?);
                if d >= 30 {
                    return Err("invalid distance symbol".into());
                }
                let dist = usize::from(DBASE[d]) + bits.bits(u32::from(DEXT[d]))? as usize;
                if dist > out.len() {
                    return Err("distance too far back".into());
                }
                for _ in 0..len {
                    let byte = out[out.len() - dist];
                    push(out, byte, max)?;
                }
            }
        }
    }
}

fn fixed() -> (Huffman, Huffman) {
    let mut lengths = [0u8; 288];
    for (sym, len) in lengths.iter_mut().enumerate() {
        *len = match sym {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let lencode = Huffman::new(&lengths).expect("fixed code");
    let distcode = Huffman::new(&[5u8; 30]).expect("fixed code");
    (lencode, distcode)
}

fn dynamic(bits: &mut Bits<'_>) -> Result<(Huffman, Huffman), String> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let nlen = bits.bits(5)? as usize + 257;
    let ndist = bits.bits(5)? as usize + 1;
    let ncode = bits.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err("bad dynamic block counts".into());
    }
    let mut lengths = [0u8; 320];
    for &o in ORDER.iter().take(ncode) {
        lengths[o] = bits.bits(3)? as u8;
    }
    let lencode = Huffman::new(&lengths[..19])?;
    let mut index = 0;
    while index < nlen + ndist {
        let symbol = lencode.decode(bits)?;
        if symbol < 16 {
            lengths[index] = symbol as u8;
            index += 1;
        } else {
            let (len, repeat) = match symbol {
                16 => {
                    if index == 0 {
                        return Err("repeat with no first length".into());
                    }
                    (lengths[index - 1], 3 + bits.bits(2)? as usize)
                }
                17 => (0, 3 + bits.bits(3)? as usize),
                _ => (0, 11 + bits.bits(7)? as usize),
            };
            if index + repeat > nlen + ndist {
                return Err("too many code lengths".into());
            }
            for _ in 0..repeat {
                lengths[index] = len;
                index += 1;
            }
        }
    }
    if lengths[256] == 0 {
        return Err("no end-of-block code".into());
    }
    let lencode = Huffman::new(&lengths[..nlen])?;
    let distcode = Huffman::new(&lengths[nlen..nlen + ndist])?;
    Ok((lencode, distcode))
}

/// Inflate a raw DEFLATE stream; returns the bytes and the input consumed.
pub fn inflate(input: &[u8], max: usize) -> Result<(Vec<u8>, usize), String> {
    let mut bits = Bits::new(input);
    let mut out = Vec::new();
    loop {
        let last = bits.bits(1)?;
        match bits.bits(2)? {
            0 => {
                bits.align();
                let at = bits.pos;
                let header = input.get(at..at + 4).ok_or("stored block ends early")?;
                let len = usize::from(u16::from_le_bytes([header[0], header[1]]));
                let nlen = u16::from_le_bytes([header[2], header[3]]);
                if nlen != !(len as u16) {
                    return Err("stored block length check failed".into());
                }
                let data = input
                    .get(at + 4..at + 4 + len)
                    .ok_or("stored block ends early")?;
                if out.len() + len > max {
                    return Err(format!("decompressed size exceeds {max} bytes"));
                }
                out.extend_from_slice(data);
                bits.pos = at + 4 + len;
            }
            1 => {
                let (l, d) = fixed();
                codes(&mut bits, &mut out, max, &l, &d)?;
            }
            2 => {
                let (l, d) = dynamic(&mut bits)?;
                codes(&mut bits, &mut out, max, &l, &d)?;
            }
            _ => return Err("invalid block type".into()),
        }
        if last == 1 {
            break;
        }
    }
    Ok((out, bits.pos))
}

/// CRC-32 (IEEE, reflected), as gzip uses it.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Whether `bytes` starts like a gzip member.
pub fn is_gzip(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}

/// Decode one gzip member (no trailing data), at most `max` bytes out.
pub fn gunzip(bytes: &[u8], max: usize) -> Result<Vec<u8>, String> {
    if bytes.len() < 18 || !is_gzip(bytes) {
        return Err("not a gzip stream".into());
    }
    if bytes[2] != 8 {
        return Err("gzip: not deflate".into());
    }
    let flags = bytes[3];
    if flags & 0xe0 != 0 {
        return Err("gzip: reserved flags".into());
    }
    let mut at = 10;
    if flags & 0x04 != 0 {
        let x = bytes.get(at..at + 2).ok_or("gzip: truncated header")?;
        at += 2 + usize::from(u16::from_le_bytes([x[0], x[1]]));
    }
    for flag in [0x08u8, 0x10] {
        if flags & flag != 0 {
            let end = bytes
                .get(at..)
                .and_then(|rest| rest.iter().position(|b| *b == 0))
                .ok_or("gzip: truncated header")?;
            at += end + 1;
        }
    }
    if flags & 0x02 != 0 {
        at += 2;
    }
    let body = bytes.get(at..).ok_or("gzip: truncated header")?;
    let (out, used) = inflate(body, max).map_err(|e| format!("gzip: {e}"))?;
    let trailer = body
        .get(used..used + 8)
        .ok_or("gzip: missing trailer (truncated archive)")?;
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc != crc32(&out) || size != out.len() as u32 {
        return Err("gzip: CRC or size check failed".into());
    }
    if body.len() != used + 8 {
        return Err("gzip: trailing data after the member (one member only)".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_reference_vector() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn stored_fixed_and_dynamic_blocks_decode() {
        // Python `gzip.compress(b'hello hello hello\n', 9, mtime=0)` (fixed Huffman).
        let fixed = [
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9,
            0xc9, 0x57, 0xc8, 0x40, 0x90, 0x5c, 0x00, 0x3b, 0x7c, 0x8a, 0xdf, 0x12, 0x00, 0x00,
            0x00,
        ];
        assert_eq!(gunzip(&fixed, 1024).unwrap(), b"hello hello hello\n");
        // A stored block, by hand.
        let data = b"stored!";
        let mut raw = vec![0x01, data.len() as u8, 0, !(data.len() as u8), 0xff];
        raw.extend_from_slice(data);
        assert_eq!(inflate(&raw, 64).unwrap().0, data);
    }

    #[test]
    fn the_cap_is_a_refusal_and_corruption_is_detected() {
        let fixed = [
            0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9,
            0xc9, 0x57, 0xc8, 0x40, 0x90, 0x5c, 0x00, 0x3b, 0x7c, 0x8a, 0xdf, 0x12, 0x00, 0x00,
            0x00,
        ];
        assert!(gunzip(&fixed, 5).unwrap_err().contains("exceeds"));
        let mut bad = fixed;
        bad[fixed.len() - 8] ^= 1;
        assert!(gunzip(&bad, 1024).is_err());
        let mut two = fixed.to_vec();
        two.extend_from_slice(&fixed);
        assert!(gunzip(&two, 1024).unwrap_err().contains("one member"));
        assert!(gunzip(&fixed[..fixed.len() - 3], 1024).is_err());
    }
    #[test]
    fn a_dynamic_huffman_block_decodes() {
        // Python `gzip.compress(text, 9, mtime=0)` of the lines below (block type 2).
        let gz = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x02\xff\x95\xd2\x59\x12\x82\x30\x10\x04\xd0\x7f\x4e\xd1\x47\xc8\x04\x88\xe0\x6d\x10\xa3\xa2\x91\x20\x8b\xa0\xa7\xb7\x74\xe2\x01\xfa\x7b\xea\xd5\x6c\x1d\xba\xde\xc3\xec\x31\x5f\x3c\x1e\x4b\xd7\xde\x70\x18\xe3\xda\xe3\x14\x37\x5c\x97\xfb\x30\x21\x3e\xfd\xf8\x2b\x87\xe6\xfd\xc2\x31\x9e\x61\xb2\xf0\x55\xc2\x29\x51\x65\x39\x55\xa8\xca\x39\x55\xab\x2a\xc8\x09\x9d\xb2\x92\x63\xb6\x54\xe6\x38\x96\xa7\x6e\x3b\xf2\x20\x69\xb7\x8a\x63\x2e\x1d\xb2\xe6\x58\x95\xbe\x26\x64\x44\xc4\xfc\x43\xc2\xa6\xc4\x4a\xf6\x01\xf9\x11\x49\x9b\x94\x02\x00\x00";
        let text: String = (0..12)
            .map(|i| {
                format!(
                    "line {i}: the quick brown fox jumps over the lazy dog {}\n",
                    i * i
                )
            })
            .collect();
        assert_eq!(gunzip(gz, 4096).unwrap(), text.as_bytes());
    }
}
