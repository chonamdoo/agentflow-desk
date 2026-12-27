use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

pub struct AsciiNeedleSet {
    needles: Vec<Vec<u8>>,
    first_mask: [bool; 256],
    pair_bits: [u64; 16],
    by_first: Vec<Vec<usize>>,
    has_short: bool,
}

impl AsciiNeedleSet {
    pub fn new(raw_needles: impl IntoIterator<Item = Vec<u8>>) -> Self {
        let mut needles = Vec::new();
        let mut first_mask = [false; 256];
        let mut pair_bits = [0u64; 16];
        let mut by_first: Vec<Vec<usize>> = vec![Vec::new(); 256];
        let mut has_short = false;
        for needle in raw_needles {
            if needle.is_empty() {
                continue;
            }
            let lower: Vec<u8> = needle.iter().map(u8::to_ascii_lowercase).collect();
            let idx = needles.len();
            let b0 = lower[0] as usize;
            first_mask[b0] = true;
            first_mask[lower[0].to_ascii_uppercase() as usize] = true;
            by_first[b0].push(idx);
            if lower.len() >= 2 {
                let h = pair_hash(lower[0], lower[1]);
                pair_bits[h >> 6] |= 1u64 << (h & 63);
            } else {
                has_short = true;
            }
            needles.push(lower);
        }
        Self {
            needles,
            first_mask,
            pair_bits,
            by_first,
            has_short,
        }
    }

    pub fn matches(&self, haystack: &[u8]) -> bool {
        let hlen = haystack.len();
        if self.needles.is_empty() || hlen == 0 {
            return false;
        }
        let mut i = 0usize;
        while i < hlen {
            let raw = haystack[i];
            if self.first_mask[raw as usize] {
                let b0 = raw.to_ascii_lowercase();
                let pair_ok = self.has_short
                    || (i + 1 < hlen && {
                        let b1 = haystack[i + 1].to_ascii_lowercase();
                        let h = pair_hash(b0, b1);
                        (self.pair_bits[h >> 6] & (1u64 << (h & 63))) != 0
                    });
                if pair_ok {
                    for &idx in &self.by_first[b0 as usize] {
                        let needle = &self.needles[idx];
                        let nlen = needle.len();
                        if i + nlen <= hlen && haystack[i..i + nlen].eq_ignore_ascii_case(needle) {
                            return true;
                        }
                    }
                }
            }
            i += 1;
        }
        false
    }
}

fn pair_hash(b0: u8, b1: u8) -> usize {
    (((b0 as usize).wrapping_mul(31)).wrapping_add(b1 as usize)) & 1023
}

pub fn contains_ascii_icase(haystack: &[u8], needle: &[u8]) -> bool {
    let nlen = needle.len();
    if nlen == 0 {
        return true;
    }
    if haystack.len() < nlen {
        return false;
    }
    let first = needle[0].to_ascii_lowercase();
    let end = haystack.len() - nlen + 1;
    let mut i = 0usize;
    while i < end {
        if haystack[i].to_ascii_lowercase() == first
            && haystack[i..i + nlen].eq_ignore_ascii_case(needle)
        {
            return true;
        }
        i += 1;
    }
    false
}

pub fn parallel_workers() -> usize {
    thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 16)
}

pub fn parallel_flat_map<T, R, F>(items: &[T], min_parallel: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T, &mut Vec<R>) + Sync,
{
    let workers = parallel_workers();
    if workers <= 1 || items.len() < min_parallel {
        let mut out = Vec::new();
        for item in items {
            f(item, &mut out);
        }
        return out;
    }
    let workers = workers.min(items.len());
    let next = AtomicUsize::new(0);
    let buckets = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| {
                let mut local = Vec::new();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= items.len() {
                        break;
                    }
                    f(&items[idx], &mut local);
                }
                local
            }));
        }
        let mut out = Vec::with_capacity(workers);
        for handle in handles {
            if let Ok(local) = handle.join() {
                out.push(local);
            }
        }
        out
    });
    let total: usize = buckets.iter().map(Vec::len).sum();
    let mut merged = Vec::with_capacity(total);
    for bucket in buckets {
        merged.extend(bucket);
    }
    merged
}

pub fn parallel_flat_map_try<T, R, F>(
    items: &[T],
    min_parallel: usize,
    f: F,
) -> Result<Vec<R>, String>
where
    T: Sync,
    R: Send,
    F: Fn(&T, &mut Vec<R>) -> Result<(), String> + Sync,
{
    let workers = parallel_workers();
    if workers <= 1 || items.len() < min_parallel {
        let mut out = Vec::new();
        for item in items {
            f(item, &mut out)?;
        }
        return Ok(out);
    }
    let workers = workers.min(items.len());
    let next = AtomicUsize::new(0);
    let results = thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Result<Vec<R>, String> {
                let mut local = Vec::new();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= items.len() {
                        break;
                    }
                    f(&items[idx], &mut local)?;
                }
                Ok(local)
            }));
        }
        let mut out = Vec::with_capacity(workers);
        for handle in handles {
            match handle.join() {
                Ok(res) => out.push(res),
                Err(_) => out.push(Err("worker thread panicked".to_string())),
            }
        }
        out
    });
    let mut merged = Vec::new();
    for res in results {
        merged.extend(res?);
    }
    Ok(merged)
}

pub fn is_word_start(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
}

pub fn is_word_end(bytes: &[u8], pos: usize) -> bool {
    pos >= bytes.len() || !(bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
}

pub fn first_added_in_span(
    start_line: usize,
    end_line: usize,
    added_lines: &BTreeSet<usize>,
) -> Option<usize> {
    added_lines.range(start_line..=end_line).next().copied()
}

pub fn split_top_level(input: &str, delim: u8) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut quote: Option<u8> = None;
    let mut paren_depth = 0usize;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'(' => paren_depth += 1,
            b')' => paren_depth = paren_depth.saturating_sub(1),
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            c if c == delim && paren_depth == 0 && brace_depth == 0 && bracket_depth == 0 => {
                parts.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
}
