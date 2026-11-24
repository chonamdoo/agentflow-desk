#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const PACK_MAGIC: &[u8; 8] = b"AFPACK01";
const WINDOW_SIZE: usize = 32_768;
const WINDOW_MASK: usize = WINDOW_SIZE - 1;
const HASH_BITS: usize = 15;
const HASH_SIZE: usize = 1 << HASH_BITS;
const HASH_MASK: usize = HASH_SIZE - 1;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_CHAIN: usize = 4096;
const BLOCK_TOKENS: usize = 32_768;

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CL_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn collect_assets(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("read_dir {}: {e}", dir.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("dir entry {}: {e}", dir.display()))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta =
            fs::symlink_metadata(&path).map_err(|e| format!("metadata {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "embedded asset cannot be a symlink: {}",
                path.display()
            ));
        }
        if meta.is_dir() {
            collect_assets(root, &path, out)?;
        } else if meta.is_file() {
            println!("cargo:rerun-if-changed={}", path.display());
            let rel = path
                .strip_prefix(root)
                .map_err(|e| format!("strip assets root: {e}"))?;
            let parts: Vec<&str> = rel
                .components()
                .map(|c| {
                    c.as_os_str()
                        .to_str()
                        .ok_or_else(|| format!("non-UTF-8 asset path: {}", path.display()))
                })
                .collect::<Result<Vec<_>, _>>()?;
            out.push((parts.join("/"), path));
        }
    }
    Ok(())
}

struct BitWriter {
    out: Vec<u8>,
    buf: u64,
    bits: u32,
}

impl BitWriter {
    fn new(cap: usize) -> Self {
        Self {
            out: Vec::with_capacity(cap),
            buf: 0,
            bits: 0,
        }
    }

    fn write_lsb(&mut self, value: u32, count: u32) {
        self.buf |= u64::from(value) << self.bits;
        self.bits += count;
        while self.bits >= 8 {
            self.out.push((self.buf & 0xff) as u8);
            self.buf >>= 8;
            self.bits -= 8;
        }
    }

    fn write_msb(&mut self, code: u32, count: u32) {
        let mut rev = 0u32;
        for i in 0..count {
            rev = (rev << 1) | ((code >> i) & 1);
        }
        self.write_lsb(rev, count);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.buf & 0xff) as u8);
        }
        self.out
    }
}

#[derive(Clone, Copy)]
enum Token {
    Lit(u8),
    Match {
        len_idx: u8,
        len_extra: u16,
        dist_idx: u8,
        dist_extra: u16,
    },
}

fn build_code_lengths(freqs: &[u64], max_bits: usize) -> Vec<u8> {
    let mut lengths = vec![0u8; freqs.len()];
    let mut active: Vec<(u64, usize)> = freqs
        .iter()
        .enumerate()
        .filter(|&(_, &f)| f > 0)
        .map(|(sym, &f)| (f, sym))
        .collect();
    if active.is_empty() {
        return lengths;
    }
    if active.len() == 1 {
        lengths[active[0].1] = 1;
        return lengths;
    }
    active.sort_by_key(|&(f, sym)| (f, sym));
    let leaves: Vec<(u64, Vec<usize>)> = active.iter().map(|&(f, s)| (f, vec![s])).collect();
    let mut prev = leaves.clone();
    for _ in 1..max_bits {
        let mut packages = Vec::with_capacity(prev.len() / 2);
        let mut i = 0;
        while i + 1 < prev.len() {
            let mut syms = Vec::with_capacity(prev[i].1.len() + prev[i + 1].1.len());
            syms.extend_from_slice(&prev[i].1);
            syms.extend_from_slice(&prev[i + 1].1);
            packages.push((prev[i].0 + prev[i + 1].0, syms));
            i += 2;
        }
        let mut next = Vec::with_capacity(leaves.len() + packages.len());
        let (mut li, mut pi) = (0, 0);
        while li < leaves.len() && pi < packages.len() {
            if leaves[li].0 <= packages[pi].0 {
                next.push(leaves[li].clone());
                li += 1;
            } else {
                next.push(packages[pi].clone());
                pi += 1;
            }
        }
        next.extend_from_slice(&leaves[li..]);
        next.extend_from_slice(&packages[pi..]);
        prev = next;
    }
    for (_, syms) in prev.iter().take(2 * active.len() - 2) {
        for &sym in syms {
            lengths[sym] += 1;
        }
    }
    lengths
}

fn canonical_codes(lengths: &[u8], max_bits: usize) -> Vec<u32> {
    let mut bl_count = vec![0u32; max_bits + 1];
    for &len in lengths {
        if len > 0 {
            bl_count[usize::from(len)] += 1;
        }
    }
    let mut next_code = vec![0u32; max_bits + 1];
    let mut code = 0u32;
    for bits in 1..=max_bits {
        code = (code + bl_count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    let mut codes = vec![0u32; lengths.len()];
    for (sym, &len) in lengths.iter().enumerate() {
        if len > 0 {
            codes[sym] = next_code[usize::from(len)];
            next_code[usize::from(len)] += 1;
        }
    }
    codes
}

fn rle_code_lengths(lens: &[u8]) -> Vec<(u8, u8, u8)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lens.len() {
        let cur = lens[i];
        let mut run = 1;
        while i + run < lens.len() && lens[i + run] == cur {
            run += 1;
        }
        if cur == 0 {
            while run >= 11 {
                let take = run.min(138);
                out.push((18, (take - 11) as u8, 7));
                run -= take;
            }
            if run >= 3 {
                out.push((17, (run - 3) as u8, 3));
                run = 0;
            }
            for _ in 0..run {
                out.push((0, 0, 0));
            }
        } else {
            out.push((cur, 0, 0));
            run -= 1;
            while run >= 3 {
                let take = run.min(6);
                out.push((16, (take - 3) as u8, 2));
                run -= take;
            }
            for _ in 0..run {
                out.push((cur, 0, 0));
            }
        }
        i += lens[i..].iter().take_while(|&&b| b == cur).count();
    }
    out
}

fn write_dynamic_block(bw: &mut BitWriter, tokens: &[Token], final_block: bool) {
    let mut lit_freq = [0u64; 286];
    let mut dist_freq = [0u64; 30];
    for &tok in tokens {
        match tok {
            Token::Lit(b) => lit_freq[usize::from(b)] += 1,
            Token::Match {
                len_idx, dist_idx, ..
            } => {
                lit_freq[257 + usize::from(len_idx)] += 1;
                dist_freq[usize::from(dist_idx)] += 1;
            }
        }
    }
    lit_freq[256] = 1;
    if dist_freq.iter().all(|&f| f == 0) {
        dist_freq[0] = 1;
    }

    let lit_lens = build_code_lengths(&lit_freq, 15);
    let dist_lens = build_code_lengths(&dist_freq, 15);
    let lit_codes = canonical_codes(&lit_lens, 15);
    let dist_codes = canonical_codes(&dist_lens, 15);

    let hlit = lit_lens
        .iter()
        .rposition(|&l| l > 0)
        .map_or(257, |p| (p + 1).max(257));
    let hdist = dist_lens
        .iter()
        .rposition(|&l| l > 0)
        .map_or(1, |p| (p + 1).max(1));

    let mut combined = Vec::with_capacity(hlit + hdist);
    combined.extend_from_slice(&lit_lens[..hlit]);
    combined.extend_from_slice(&dist_lens[..hdist]);
    let rle = rle_code_lengths(&combined);

    let mut cl_freq = [0u64; 19];
    for &(sym, _, _) in &rle {
        cl_freq[usize::from(sym)] += 1;
    }
    let cl_lens = build_code_lengths(&cl_freq, 7);
    let cl_codes = canonical_codes(&cl_lens, 7);
    let hclen = CL_ORDER
        .iter()
        .rposition(|&idx| cl_lens[idx] > 0)
        .map_or(4, |p| (p + 1).max(4));

    bw.write_lsb(u32::from(final_block), 1);
    bw.write_lsb(2, 2);
    bw.write_lsb((hlit - 257) as u32, 5);
    bw.write_lsb((hdist - 1) as u32, 5);
    bw.write_lsb((hclen - 4) as u32, 4);
    for &idx in &CL_ORDER[..hclen] {
        bw.write_lsb(u32::from(cl_lens[idx]), 3);
    }
    for &(sym, extra, extra_bits) in &rle {
        let s = usize::from(sym);
        bw.write_msb(cl_codes[s], u32::from(cl_lens[s]));
        if extra_bits > 0 {
            bw.write_lsb(u32::from(extra), u32::from(extra_bits));
        }
    }
    for &tok in tokens {
        match tok {
            Token::Lit(b) => {
                let s = usize::from(b);
                bw.write_msb(lit_codes[s], u32::from(lit_lens[s]));
            }
            Token::Match {
                len_idx,
                len_extra,
                dist_idx,
                dist_extra,
            } => {
                let ls = 257 + usize::from(len_idx);
                bw.write_msb(lit_codes[ls], u32::from(lit_lens[ls]));
                let lex = u32::from(LEN_EXTRA[usize::from(len_idx)]);
                if lex > 0 {
                    bw.write_lsb(u32::from(len_extra), lex);
                }
                let ds = usize::from(dist_idx);
                bw.write_msb(dist_codes[ds], u32::from(dist_lens[ds]));
                let dex = u32::from(DIST_EXTRA[ds]);
                if dex > 0 {
                    bw.write_lsb(u32::from(dist_extra), dex);
                }
            }
        }
    }
    bw.write_msb(lit_codes[256], u32::from(lit_lens[256]));
}

fn hash3(input: &[u8], pos: usize) -> usize {
    let v = (usize::from(input[pos]) << 10)
        ^ (usize::from(input[pos + 1]) << 5)
        ^ usize::from(input[pos + 2]);
    v & HASH_MASK
}

fn find_match(input: &[u8], pos: usize, head: &[u32], prev: &[u32]) -> (usize, usize) {
    let max_len = (input.len() - pos).min(MAX_MATCH);
    if max_len < MIN_MATCH {
        return (0, 0);
    }
    let mut cur = head[hash3(input, pos)];
    let mut best_len = MIN_MATCH - 1;
    let mut best_dist = 0usize;
    let mut steps = 0usize;
    while cur != u32::MAX && steps < MAX_CHAIN {
        let cand = cur as usize;
        if pos <= cand || pos - cand > WINDOW_SIZE {
            break;
        }
        if input[cand + best_len] == input[pos + best_len]
            && input[cand] == input[pos]
            && input[cand + 1] == input[pos + 1]
            && input[cand + 2] == input[pos + 2]
        {
            let mut len = 3usize;
            while len < max_len && input[cand + len] == input[pos + len] {
                len += 1;
            }
            if len > best_len {
                best_len = len;
                best_dist = pos - cand;
                if best_len == max_len {
                    break;
                }
            }
        }
        let next = prev[cand & WINDOW_MASK];
        if next >= cur {
            break;
        }
        cur = next;
        steps += 1;
    }
    if best_len >= MIN_MATCH {
        (best_len, best_dist)
    } else {
        (0, 0)
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xedb8_8320
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc = (crc >> 8) ^ table[((crc ^ u32::from(b)) & 0xff) as usize];
    }
    !crc
}

fn make_match(length: usize, distance: usize) -> Token {
    let len_idx = LEN_BASE.partition_point(|&b| usize::from(b) <= length) - 1;
    let dist_idx = DIST_BASE.partition_point(|&b| usize::from(b) <= distance) - 1;
    Token::Match {
        len_idx: len_idx as u8,
        len_extra: (length - usize::from(LEN_BASE[len_idx])) as u16,
        dist_idx: dist_idx as u8,
        dist_extra: (distance - usize::from(DIST_BASE[dist_idx])) as u16,
    }
}

fn gzip_dynamic(input: &[u8]) -> Vec<u8> {
    let mut head = vec![u32::MAX; HASH_SIZE];
    let mut prev = vec![u32::MAX; WINDOW_SIZE];
    let mut tokens = Vec::with_capacity(input.len() / 2);
    let mut pos = 0usize;

    let insert = |p: usize, head: &mut [u32], prev: &mut [u32]| {
        if p + MIN_MATCH <= input.len() {
            let h = hash3(input, p);
            prev[p & WINDOW_MASK] = head[h];
            head[h] = p as u32;
        }
    };

    while pos < input.len() {
        let (len, dist) = find_match(input, pos, &head, &prev);
        if len >= MIN_MATCH {
            if len < MAX_MATCH && pos + 1 + MIN_MATCH <= input.len() {
                insert(pos, &mut head, &mut prev);
                let (next_len, _) = find_match(input, pos + 1, &head, &prev);
                if next_len > len {
                    tokens.push(Token::Lit(input[pos]));
                    pos += 1;
                    continue;
                }
                tokens.push(make_match(len, dist));
                for p in (pos + 1)..(pos + len) {
                    insert(p, &mut head, &mut prev);
                }
            } else {
                tokens.push(make_match(len, dist));
                for p in pos..(pos + len) {
                    insert(p, &mut head, &mut prev);
                }
            }
            pos += len;
        } else {
            insert(pos, &mut head, &mut prev);
            tokens.push(Token::Lit(input[pos]));
            pos += 1;
        }
    }

    let mut bw = BitWriter::new(input.len() / 3 + 64);
    if tokens.is_empty() {
        write_dynamic_block(&mut bw, &[], true);
    } else {
        let chunks: Vec<&[Token]> = tokens.chunks(BLOCK_TOKENS).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            write_dynamic_block(&mut bw, chunk, i + 1 == chunks.len());
        }
    }
    let deflate = bw.finish();

    let mut gz = Vec::with_capacity(10 + deflate.len() + 8);
    gz.extend_from_slice(&[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255]);
    gz.extend_from_slice(&deflate);
    gz.extend_from_slice(&crc32(input).to_le_bytes());
    gz.extend_from_slice(&(input.len() as u32).to_le_bytes());
    gz
}

fn main() -> Result<(), String> {
    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").map_err(|e| format!("CARGO_MANIFEST_DIR: {e}"))?,
    );
    let assets_root = manifest_dir.join("../../assets");
    let mut files = Vec::new();
    collect_assets(&assets_root, &assets_root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut pack = Vec::new();
    pack.extend_from_slice(PACK_MAGIC);
    pack.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (rel, full) in &files {
        let data = fs::read(full).map_err(|e| format!("read {}: {e}", full.display()))?;
        pack.extend_from_slice(&(rel.len() as u32).to_le_bytes());
        pack.extend_from_slice(rel.as_bytes());
        pack.extend_from_slice(&(data.len() as u32).to_le_bytes());
        pack.extend_from_slice(&data);
    }

    let compressed = gzip_dynamic(&pack);
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| format!("OUT_DIR: {e}"))?);
    fs::write(out_dir.join("assets.pack.gz"), compressed)
        .map_err(|e| format!("write assets.pack.gz: {e}"))?;
    Ok(())
}
