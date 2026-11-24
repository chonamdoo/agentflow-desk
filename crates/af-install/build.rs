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
const MAX_CHAIN: usize = 64;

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

    fn write_fixed_lit(&mut self, sym: u16) {
        match sym {
            0..=143 => self.write_msb(u32::from(sym) + 0x30, 8),
            144..=255 => self.write_msb(u32::from(sym - 144) + 0x190, 9),
            256..=279 => self.write_msb(u32::from(sym - 256), 7),
            280..=287 => self.write_msb(u32::from(sym - 280) + 0xc0, 8),
            _ => unreachable!("invalid lit/len symbol {sym}"),
        }
    }

    fn write_match(&mut self, length: usize, distance: usize) {
        let len_idx = LEN_BASE.partition_point(|&b| usize::from(b) <= length) - 1;
        self.write_fixed_lit(257 + len_idx as u16);
        let lex = u32::from(LEN_EXTRA[len_idx]);
        if lex > 0 {
            self.write_lsb((length - usize::from(LEN_BASE[len_idx])) as u32, lex);
        }
        let dist_idx = DIST_BASE.partition_point(|&b| usize::from(b) <= distance) - 1;
        self.write_msb(dist_idx as u32, 5);
        let dex = u32::from(DIST_EXTRA[dist_idx]);
        if dex > 0 {
            self.write_lsb((distance - usize::from(DIST_BASE[dist_idx])) as u32, dex);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push((self.buf & 0xff) as u8);
        }
        self.out
    }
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

fn gzip_fixed(input: &[u8]) -> Vec<u8> {
    let mut bw = BitWriter::new(input.len() / 2 + 32);
    // Single final fixed-Huffman block (BFINAL=1, BTYPE=01).
    bw.write_lsb(1, 1);
    bw.write_lsb(1, 2);

    let mut head = vec![u32::MAX; HASH_SIZE];
    let mut prev = vec![u32::MAX; WINDOW_SIZE];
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
                if next_len > len + 1 {
                    bw.write_fixed_lit(u16::from(input[pos]));
                    pos += 1;
                    continue;
                }
                bw.write_match(len, dist);
                for p in (pos + 1)..(pos + len) {
                    insert(p, &mut head, &mut prev);
                }
            } else {
                bw.write_match(len, dist);
                for p in pos..(pos + len) {
                    insert(p, &mut head, &mut prev);
                }
            }
            pos += len;
        } else {
            insert(pos, &mut head, &mut prev);
            bw.write_fixed_lit(u16::from(input[pos]));
            pos += 1;
        }
    }
    bw.write_fixed_lit(256);
    let deflate = bw.finish();

    let mut gz = Vec::with_capacity(10 + deflate.len() + 8);
    // Deterministic RFC 1952 header: MTIME=0, XFL=0, OS=255 (unknown).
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

    let compressed = gzip_fixed(&pack);
    let out_dir = PathBuf::from(env::var("OUT_DIR").map_err(|e| format!("OUT_DIR: {e}"))?);
    fs::write(out_dir.join("assets.pack.gz"), compressed)
        .map_err(|e| format!("write assets.pack.gz: {e}"))?;
    Ok(())
}
