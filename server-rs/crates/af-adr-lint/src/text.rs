use std::cell::Cell;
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

static ACTIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static IN_PARALLEL_WORKER: Cell<bool> = const { Cell::new(false) };
}

struct WorkerBudgetGuard(usize);

impl Drop for WorkerBudgetGuard {
    fn drop(&mut self) {
        if self.0 > 0 {
            ACTIVE_WORKERS.fetch_sub(self.0, Ordering::AcqRel);
        }
    }
}

struct InWorkerFlagGuard(bool);

impl InWorkerFlagGuard {
    fn enter() -> Self {
        let prev = IN_PARALLEL_WORKER.with(|flag| flag.replace(true));
        Self(prev)
    }
}

impl Drop for InWorkerFlagGuard {
    fn drop(&mut self) {
        IN_PARALLEL_WORKER.with(|flag| flag.set(self.0));
    }
}

fn reserve_extra_workers(max_extra: usize) -> WorkerBudgetGuard {
    if max_extra == 0 || IN_PARALLEL_WORKER.with(Cell::get) {
        return WorkerBudgetGuard(0);
    }
    let limit = parallel_workers();
    let per_call_cap = limit.div_ceil(2).min(max_extra);
    let mut current = ACTIVE_WORKERS.load(Ordering::Relaxed);
    loop {
        if current >= limit {
            return WorkerBudgetGuard(0);
        }
        let avail = limit - current;
        let take = avail.min(per_call_cap);
        match ACTIVE_WORKERS.compare_exchange_weak(
            current,
            current + take,
            Ordering::AcqRel,
            Ordering::Relaxed,
        ) {
            Ok(_) => return WorkerBudgetGuard(take),
            Err(actual) => current = actual,
        }
    }
}

pub fn parallel_flat_map<T, R, F>(items: &[T], min_parallel: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T, &mut Vec<R>) + Sync,
{
    if items.len() < min_parallel || IN_PARALLEL_WORKER.with(Cell::get) {
        let mut out = Vec::new();
        for item in items {
            f(item, &mut out);
        }
        return out;
    }
    let chunk_size = min_parallel.max(16);
    let mut offset = 0usize;
    let mut merged = Vec::new();
    while offset < items.len() {
        let remaining = items.len() - offset;
        let guard = reserve_extra_workers(remaining.saturating_sub(1));
        if guard.0 == 0 {
            let end = (offset + chunk_size).min(items.len());
            for item in &items[offset..end] {
                f(item, &mut merged);
            }
            offset = end;
            continue;
        }
        let slice = &items[offset..];
        let extra = guard.0;
        let next = AtomicUsize::new(0);
        let mut indexed_buckets = thread::scope(|scope| {
            let mut handles = Vec::with_capacity(extra);
            for _ in 0..extra {
                handles.push(scope.spawn(|| {
                    let _flag = InWorkerFlagGuard::enter();
                    let mut local = Vec::new();
                    loop {
                        let idx = next.fetch_add(1, Ordering::Relaxed);
                        if idx >= slice.len() {
                            break;
                        }
                        let mut item_out = Vec::new();
                        f(&slice[idx], &mut item_out);
                        if !item_out.is_empty() {
                            local.push((idx, item_out));
                        }
                    }
                    local
                }));
            }
            let _flag = InWorkerFlagGuard::enter();
            let mut all = Vec::new();
            loop {
                let idx = next.fetch_add(1, Ordering::Relaxed);
                if idx >= slice.len() {
                    break;
                }
                let mut item_out = Vec::new();
                f(&slice[idx], &mut item_out);
                if !item_out.is_empty() {
                    all.push((idx, item_out));
                }
            }
            let mut first_panic = None;
            for handle in handles {
                match handle.join() {
                    Ok(local) => all.extend(local),
                    Err(payload) => {
                        if first_panic.is_none() {
                            first_panic = Some(payload);
                        }
                    }
                }
            }
            drop(guard);
            if let Some(payload) = first_panic {
                std::panic::resume_unwind(payload);
            }
            all
        });
        indexed_buckets.sort_by_key(|(idx, _)| *idx);
        for (_, bucket) in indexed_buckets {
            merged.extend(bucket);
        }
        break;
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
    if items.len() < min_parallel || IN_PARALLEL_WORKER.with(Cell::get) {
        let mut out = Vec::new();
        for item in items {
            f(item, &mut out)?;
        }
        return Ok(out);
    }
    let chunk_size = min_parallel.max(16);
    let mut offset = 0usize;
    let mut merged = Vec::new();
    while offset < items.len() {
        let remaining = items.len() - offset;
        let guard = reserve_extra_workers(remaining.saturating_sub(1));
        if guard.0 == 0 {
            let end = (offset + chunk_size).min(items.len());
            for item in &items[offset..end] {
                f(item, &mut merged)?;
            }
            offset = end;
            continue;
        }
        let slice = &items[offset..];
        let extra = guard.0;
        let next = AtomicUsize::new(0);
        let first_err_idx = AtomicUsize::new(usize::MAX);
        let (mut indexed_results, panicked) = thread::scope(|scope| {
            let run_worker = || -> Vec<(usize, Result<Vec<R>, String>)> {
                let _flag = InWorkerFlagGuard::enter();
                let mut local = Vec::new();
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= slice.len() || idx >= first_err_idx.load(Ordering::Acquire) {
                        break;
                    }
                    let mut item_out = Vec::new();
                    match f(&slice[idx], &mut item_out) {
                        Ok(()) => {
                            if !item_out.is_empty() {
                                local.push((idx, Ok(item_out)));
                            }
                        }
                        Err(err) => {
                            first_err_idx.fetch_min(idx, Ordering::AcqRel);
                            local.push((idx, Err(err)));
                            break;
                        }
                    }
                }
                local
            };
            let mut handles = Vec::with_capacity(extra);
            for _ in 0..extra {
                handles.push(scope.spawn(run_worker));
            }
            let mut all = run_worker();
            let mut panicked = false;
            for handle in handles {
                match handle.join() {
                    Ok(local) => all.extend(local),
                    Err(_) => panicked = true,
                }
            }
            drop(guard);
            (all, panicked)
        });
        if panicked {
            return Err("worker thread panicked".to_string());
        }
        indexed_results.sort_by_key(|(idx, _)| *idx);
        for (_, res) in indexed_results {
            merged.extend(res?);
        }
        break;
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
