use std::time::Instant;

const MAX_CODE_BITS: usize = 15;

#[derive(Debug)]
pub enum InflateError {
    Invalid(&'static str),
    Limit,
}

type InflateResult<T> = Result<T, InflateError>;

pub fn inflate(
    data: &[u8],
    limit: usize,
    deadline: Option<Instant>,
) -> InflateResult<(Vec<u8>, usize)> {
    let mut reader = BitReader::new(data, deadline);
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
            _ => return Err(InflateError::Invalid("Invalid deflate block type")),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok((out, reader.byte_pos))
}

struct BitReader<'a> {
    data: &'a [u8],
    deadline: Option<Instant>,
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], deadline: Option<Instant>) -> Self {
        Self {
            data,
            deadline,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure_bits(&mut self, needed: u8) -> InflateResult<()> {
        while self.bit_count < needed {
            if self.byte_pos.is_multiple_of(4096)
                && self.deadline.is_some_and(|end| Instant::now() >= end)
            {
                return Err(InflateError::Limit);
            }
            let Some(&next) = self.data.get(self.byte_pos) else {
                return Err(InflateError::Invalid("Unexpected end of deflate bitstream"));
            };
            self.byte_pos += 1;
            self.bit_buf |= u64::from(next) << self.bit_count;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, count: u8) -> InflateResult<u32> {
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

    fn read_aligned_u16(&mut self) -> InflateResult<u16> {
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
    fn from_lengths(lengths: &[u8], require_complete: bool) -> InflateResult<Self> {
        let mut counts = [0u16; MAX_CODE_BITS + 1];
        for &len in lengths {
            let bits = usize::from(len);
            if bits > MAX_CODE_BITS {
                return Err(InflateError::Invalid("Huffman code length exceeds limit"));
            }
            if bits > 0 {
                counts[bits] = counts[bits].saturating_add(1);
            }
        }
        let mut offsets = [0usize; MAX_CODE_BITS + 1];
        let mut total = 0usize;
        let mut available = 1usize;
        for bits in 1..=MAX_CODE_BITS {
            available = (available * 2)
                .checked_sub(usize::from(counts[bits]))
                .ok_or(InflateError::Invalid("Oversubscribed Huffman tree"))?;
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }
        if available != 0 && (require_complete || (total != 0 && (total != 1 || counts[1] != 1))) {
            return Err(InflateError::Invalid("Incomplete Huffman tree"));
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

    fn decode(&self, reader: &mut BitReader<'_>) -> InflateResult<u16> {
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
                    .ok_or(InflateError::Invalid("Invalid Huffman symbol index"));
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::Invalid(
            "Invalid Huffman code in deflate stream",
        ))
    }
}

fn fixed_huffman_tables() -> InflateResult<(HuffmanTable, HuffmanTable)> {
    let mut lit_lengths = [0u8; 288];
    lit_lengths[0..144].fill(8);
    lit_lengths[144..256].fill(9);
    lit_lengths[256..280].fill(7);
    lit_lengths[280..288].fill(8);
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTable::from_lengths(&lit_lengths, false)?,
        HuffmanTable::from_lengths(&dist_lengths, false)?,
    ))
}

fn read_dynamic_tables(reader: &mut BitReader<'_>) -> InflateResult<(HuffmanTable, HuffmanTable)> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = (reader.read_bits(5)? as usize) + 257;
    let hdist = (reader.read_bits(5)? as usize) + 1;
    let hclen = (reader.read_bits(4)? as usize) + 4;
    if hlit > 286 || hdist > 30 {
        return Err(InflateError::Invalid(
            "Dynamic Huffman header out of bounds",
        ));
    }
    let mut code_lengths = [0u8; 19];
    for i in 0..hclen {
        code_lengths[ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let code_table = HuffmanTable::from_lengths(&code_lengths, true)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = code_table.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().ok_or(InflateError::Invalid(
                    "Invalid repeat code in Huffman table",
                ))?;
                let repeat = (reader.read_bits(2)? as usize) + 3;
                if lengths.len() + repeat > total {
                    return Err(InflateError::Invalid("Huffman length repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, prev);
            }
            17 => {
                let repeat = (reader.read_bits(3)? as usize) + 3;
                if lengths.len() + repeat > total {
                    return Err(InflateError::Invalid("Huffman zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = (reader.read_bits(7)? as usize) + 11;
                if lengths.len() + repeat > total {
                    return Err(InflateError::Invalid("Huffman long zero repeat overflow"));
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err(InflateError::Invalid("Unknown Huffman length symbol")),
        }
    }
    if lengths[256] == 0 {
        return Err(InflateError::Invalid("Missing end of block"));
    }
    let lit_table = HuffmanTable::from_lengths(&lengths[..hlit], false)?;
    let dist_table = HuffmanTable::from_lengths(&lengths[hlit..], false)?;
    Ok((lit_table, dist_table))
}

fn inflate_stored(
    reader: &mut BitReader<'_>,
    out: &mut Vec<u8>,
    limit: usize,
) -> InflateResult<()> {
    reader.align_byte();
    let len = reader.read_aligned_u16()?;
    let nlen = reader.read_aligned_u16()?;
    if len != !nlen {
        return Err(InflateError::Invalid("Corrupt deflate stored block length"));
    }
    let len = usize::from(len);
    if out.len().saturating_add(len) > limit {
        return Err(InflateError::Limit);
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
) -> InflateResult<()> {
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
                return Err(InflateError::Limit);
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let len_idx = usize::from(sym)
                .checked_sub(257)
                .filter(|&i| i < LEN_BASE.len())
                .ok_or(InflateError::Invalid("Invalid deflate length symbol"))?;
            let length = LEN_BASE[len_idx] + (reader.read_bits(LEN_EXTRA[len_idx])? as usize);
            let dist_sym = usize::from(dist_table.decode(reader)?);
            if dist_sym >= DIST_BASE.len() {
                return Err(InflateError::Invalid("Invalid deflate distance symbol"));
            }
            let distance = DIST_BASE[dist_sym] + (reader.read_bits(DIST_EXTRA[dist_sym])? as usize);
            if distance == 0 || distance > out.len() {
                return Err(InflateError::Invalid(
                    "Invalid deflate back-reference distance",
                ));
            }
            if out.len().saturating_add(length) > limit {
                return Err(InflateError::Limit);
            }
            for _ in 0..length {
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
    }
}
