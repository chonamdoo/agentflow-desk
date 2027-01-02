mod xml;

use std::collections::BTreeMap;
use std::time::Instant;

use af_desk_core::raw_deflate::{self, InflateError};

use super::{ReadError, document};
use ReadError::{Boundary, Limit, Parse, Unsupported};

type Result<T> = std::result::Result<T, ReadError>;
const MAX_EXPANDED: usize = 16 * 1024 * 1024;

fn take<'a>(input: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (head, tail) = input.split_at_checked(len).ok_or(Parse)?;
    *input = tail;
    Ok(head)
}

fn short(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn word(bytes: &[u8], at: usize) -> usize {
    short(bytes, at) | (short(bytes, at + 2) << 16)
}

fn check_extra(mut extra: &[u8]) -> Result<()> {
    while !extra.is_empty() {
        let header = take(&mut extra, 4)?;
        if short(header, 0) == 1 {
            return Err(Unsupported);
        }
        take(&mut extra, short(header, 2))?;
    }
    Ok(())
}

fn check_name(name: &str) -> Result<()> {
    if name.contains(['\0', '\\', ':'])
        || name
            .strip_suffix('/')
            .unwrap_or(name)
            .split('/')
            .any(|p| matches!(p, "" | "." | ".."))
    {
        return Err(Boundary);
    }
    Ok(())
}

struct Entry<'a> {
    compressed: &'a [u8],
    method: usize,
    size: usize,
    crc: u32,
}

impl Entry<'_> {
    fn unpack(&self, deadline: Instant) -> Result<Vec<u8>> {
        let bytes = match self.method {
            0 if self.compressed.len() > self.size => return Err(Limit),
            0 => self.compressed.to_vec(),
            8 => {
                let (decoded, consumed) =
                    raw_deflate::inflate(self.compressed, self.size, Some(deadline)).map_err(
                        |err| match err {
                            InflateError::Limit => Limit,
                            InflateError::Invalid(_) => Parse,
                        },
                    )?;
                if consumed != self.compressed.len() {
                    return Err(Parse);
                }
                decoded
            }
            _ => return Err(Unsupported),
        };
        if bytes.len() != self.size || af_redact::crc32(&bytes) != self.crc {
            return Err(Parse);
        }
        Ok(bytes)
    }
}

fn directory(bytes: &[u8]) -> Result<BTreeMap<&str, Entry<'_>>> {
    let last = bytes.len().checked_sub(22).ok_or(Parse)?;
    let end = (last.saturating_sub(65535)..=last)
        .rev()
        .find(|&i| &bytes[i..i + 4] == b"PK\x05\x06" && i + short(bytes, i + 20) == last)
        .ok_or(Parse)?;
    let footer = &bytes[end..];
    let count = short(footer, 10);
    let length = word(footer, 12);
    let offset = word(footer, 16);
    if (end >= 20 && &bytes[end - 20..end - 16] == b"PK\x06\x07")
        || count == 0xffff
        || length == 0xffff_ffff
        || offset == 0xffff_ffff
    {
        return Err(Unsupported);
    }
    if count > 512 || length > 512 * 1024 {
        return Err(Limit);
    }
    if word(footer, 4) != 0 || short(footer, 8) != count || offset.checked_add(length) != Some(end)
    {
        return Err(Parse);
    }
    let (payload, mut headers) = bytes[..end].split_at(offset);
    let mut entries = BTreeMap::new();
    let mut ranges = Vec::with_capacity(count);
    for _ in 0..count {
        let header = take(&mut headers, 46)?;
        if &header[..4] != b"PK\x01\x02" || short(header, 34) != 0 {
            return Err(Parse);
        }
        let flags = short(header, 8);
        let method = short(header, 10);
        let packed = word(header, 20);
        let size = word(header, 24);
        let start = word(header, 42);
        if flags & 1 != 0
            || !matches!(method, 0 | 8)
            || [packed, size, start].contains(&0xffff_ffff)
        {
            return Err(Unsupported);
        }
        if !matches!(short(header, 40) & 0o170000, 0 | 0o040000 | 0o100000) {
            return Err(Boundary);
        }
        let name =
            std::str::from_utf8(take(&mut headers, short(header, 28))?).map_err(|_| Parse)?;
        check_name(name)?;
        check_extra(take(&mut headers, short(header, 30))?)?;
        take(&mut headers, short(header, 32))?;
        if size > 100 * 1024 && size > packed.saturating_mul(100) {
            return Err(Limit);
        }
        let mut local = payload.get(start..).ok_or(Parse)?;
        let head = take(&mut local, 30)?;
        if short(head, 6) & 1 != 0 {
            return Err(Unsupported);
        }
        if &head[..4] != b"PK\x03\x04" || short(head, 6) != flags || short(head, 8) != method {
            return Err(Parse);
        }
        let local_name =
            std::str::from_utf8(take(&mut local, short(head, 26))?).map_err(|_| Parse)?;
        check_name(local_name)?;
        if local_name != name {
            return Err(Parse);
        }
        check_extra(take(&mut local, short(head, 28))?)?;
        let compressed = take(&mut local, packed)?;
        let metadata = if flags & 8 != 0 {
            if let Some(rest) = local.strip_prefix(b"PK\x07\x08") {
                local = rest;
            }
            take(&mut local, 12)?
        } else {
            &head[14..26]
        };
        if word(metadata, 8) > size {
            return Err(Limit);
        }
        if metadata != &header[16..28] {
            return Err(Parse);
        }
        ranges.push((start, payload.len() - local.len()));
        let entry = Entry {
            compressed,
            method,
            size,
            crc: word(header, 16) as u32,
        };
        if entries.insert(name, entry).is_some() {
            return Err(Parse);
        }
    }
    ranges.sort_unstable();
    if !headers.is_empty() || ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(Parse);
    }
    Ok(entries)
}

fn page_number(name: &str, prefix: &str) -> Option<u32> {
    let digits = name.strip_prefix(prefix)?.strip_suffix(".xml")?;
    if digits.len() > 9 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

pub(super) fn extract(kind: &str, bytes: &[u8]) -> Result<String> {
    let deadline = Instant::now() + document::TIMEOUT;
    let entries = directory(bytes)?;
    let mut parts = Vec::new();
    match kind {
        "docx" => parts.push(("document", entries.get("word/document.xml").ok_or(Parse)?)),
        "xlsx" | "pptx" => {
            let (prefix, root) = if kind == "xlsx" {
                if let Some(strings) = entries.get("xl/sharedStrings.xml") {
                    parts.push(("sst", strings));
                }
                ("xl/worksheets/sheet", "worksheet")
            } else {
                ("ppt/slides/slide", "sld")
            };
            let mut pages: Vec<_> = entries
                .iter()
                .filter_map(|(name, entry)| page_number(name, prefix).map(|n| (n, entry)))
                .collect();
            if pages.is_empty() {
                return Err(Parse);
            }
            pages.sort_by_key(|(n, _)| *n);
            parts.extend(pages.into_iter().map(|(_, entry)| (root, entry)));
        }
        _ => return Err(Unsupported),
    }
    let mut remaining = MAX_EXPANDED;
    for (_, entry) in &parts {
        remaining = remaining.checked_sub(entry.size).ok_or(Limit)?;
    }
    let mut text = xml::Text::default();
    for (root, entry) in parts {
        if Instant::now() >= deadline {
            return Err(Limit);
        }
        text.parse(root, &entry.unpack(deadline)?, deadline)?;
    }
    Ok(text.finish())
}
