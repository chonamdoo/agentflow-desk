use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

use crate::adapter::{GraphEdge, GraphPayload};
use crate::glob::normalize_posix_path;
use crate::schema::GRAPH_PROTOCOL_VERSION;

const CRATE_ROOT_PARENTS: &[&str] = &["server-rs/crates", "experiments/desk-gpui/crates", "crates"];
const WS_CRATE_PREFIXES: &[&str] = &["af_", "desk_"];
const POLICY_STD_NODES: &[&str] = &[
    "std::env",
    "std::fs",
    "std::io",
    "std::net",
    "std::process",
    "std::thread",
    "std::time",
];

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_str(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && is_ident_start(b[0]) && b[1..].iter().all(|&c| is_ident_byte(c))
}

fn is_ws_crate_prefix(name: &str) -> bool {
    WS_CRATE_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn normalize_crate_ident(name: &str) -> String {
    name.trim().replace('-', "_")
}

fn char_len_at(bytes: &[u8], i: usize) -> usize {
    let b = bytes[i];
    if b < 0x80 {
        1
    } else if b & 0xE0 == 0xC0 {
        2
    } else if b & 0xF0 == 0xE0 {
        3
    } else {
        4
    }
}

fn blank_preserving_newlines(src: &str, out: &mut String) {
    for ch in src.chars() {
        out.push(if ch == '\n' { '\n' } else { ' ' });
    }
}

fn blank_bytes_preserving_newlines(src: &str, start: usize, end: usize) -> Vec<u8> {
    let mut out = src.as_bytes().to_vec();
    for b in &mut out[start..end] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
    out
}

fn mask_span_ascii(bytes: &mut [u8], start: usize, end: usize) {
    for b in &mut bytes[start..end] {
        if *b != b'\n' {
            *b = b' ';
        }
    }
}

fn try_char_lit_end(bytes: &[u8], pos: usize) -> Option<usize> {
    let n = bytes.len();
    if pos > 0 && is_ident_byte(bytes[pos - 1]) {
        let prev_is_b_prefix =
            bytes[pos - 1] == b'b' && (pos == 1 || !is_ident_byte(bytes[pos - 2]));
        if !prev_is_b_prefix {
            return None;
        }
    }
    if pos + 2 >= n {
        return None;
    }
    let c1 = bytes[pos + 1];
    if c1 == b'\\' {
        let mut j = pos + 2;
        if j >= n {
            return None;
        }
        let esc = bytes[j];
        if esc == b'u' && j + 1 < n && bytes[j + 1] == b'{' {
            j += 2;
            while j < n && bytes[j] != b'}' && bytes[j] != b'\n' {
                j += 1;
            }
            if j + 1 < n && bytes[j] == b'}' && bytes[j + 1] == b'\'' {
                return Some(j + 2);
            }
            return None;
        }
        if esc == b'x' {
            if j + 3 < n && bytes[j + 3] == b'\'' {
                return Some(j + 4);
            }
            return None;
        }
        if j + 1 < n && bytes[j + 1] == b'\'' {
            return Some(j + 2);
        }
        return None;
    }
    let clen = char_len_at(bytes, pos + 1);
    if c1 != b'\'' && c1 != b'\n' && pos + 1 + clen < n && bytes[pos + 1 + clen] == b'\'' {
        return Some(pos + 2 + clen);
    }
    None
}

fn try_raw_string_prefix_end(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    let n = bytes.len();
    if pos > 0 && is_ident_byte(bytes[pos - 1]) {
        return None;
    }
    let mut j = pos;
    if bytes[j] == b'b' || bytes[j] == b'c' {
        j += 1;
    }
    if j >= n || bytes[j] != b'r' {
        return None;
    }
    j += 1;
    let mut hashes = 0usize;
    while j < n && bytes[j] == b'#' {
        hashes += 1;
        j += 1;
    }
    if j < n && bytes[j] == b'"' {
        Some((j, hashes))
    } else {
        None
    }
}

fn find_raw_close(bytes: &[u8], start: usize, hashes: usize) -> Option<usize> {
    let n = bytes.len();
    let mut i = start;
    while i < n {
        if bytes[i] == b'"' {
            if hashes == 0 {
                return Some(i + 1);
            }
            if i + hashes < n && bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#') {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    None
}

fn lex_strip_rust(src: &str) -> String {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0usize;
    let mut copy_from = 0usize;

    while i < n {
        let b = bytes[i];
        match b {
            b'/' if i + 1 < n && bytes[i + 1] == b'/' => {
                out.push_str(&src[copy_from..i]);
                let mut j = i + 2;
                while j < n && bytes[j] != b'\n' {
                    j += 1;
                }
                blank_preserving_newlines(&src[i..j], &mut out);
                i = j;
                copy_from = i;
            }
            b'/' if i + 1 < n && bytes[i + 1] == b'*' => {
                out.push_str(&src[copy_from..i]);
                let mut depth = 1usize;
                let mut j = i + 2;
                while j < n && depth > 0 {
                    if bytes[j] == b'/' && j + 1 < n && bytes[j + 1] == b'*' {
                        depth += 1;
                        j += 2;
                    } else if bytes[j] == b'*' && j + 1 < n && bytes[j + 1] == b'/' {
                        depth -= 1;
                        j += 2;
                    } else {
                        j += 1;
                    }
                }
                blank_preserving_newlines(&src[i..j], &mut out);
                i = j;
                copy_from = i;
            }
            b'\'' => {
                if let Some(end_pos) = try_char_lit_end(bytes, i) {
                    out.push_str(&src[copy_from..i]);
                    for _ in 0..(end_pos - i) {
                        out.push(' ');
                    }
                    i = end_pos;
                    copy_from = i;
                } else {
                    i += 1;
                }
            }
            b'r' | b'b' | b'c' => {
                if let Some((quote_pos, hashes)) = try_raw_string_prefix_end(bytes, i) {
                    out.push_str(&src[copy_from..i]);
                    let end_pos = find_raw_close(bytes, quote_pos + 1, hashes).unwrap_or(n);
                    blank_preserving_newlines(&src[i..end_pos], &mut out);
                    i = end_pos;
                    copy_from = i;
                } else if (b == b'b' || b == b'c')
                    && i + 1 < n
                    && bytes[i + 1] == b'"'
                    && (i == 0 || !is_ident_byte(bytes[i - 1]))
                {
                    out.push_str(&src[copy_from..i]);
                    let mut j = i + 2;
                    while j < n {
                        let c = bytes[j];
                        if c == b'\\' && j + 1 < n {
                            j += 1 + char_len_at(bytes, j + 1);
                            continue;
                        }
                        if c == b'"' {
                            j += 1;
                            break;
                        }
                        j += char_len_at(bytes, j);
                    }
                    blank_preserving_newlines(&src[i..j], &mut out);
                    i = j;
                    copy_from = i;
                } else {
                    i += 1;
                }
            }
            b'"' => {
                out.push_str(&src[copy_from..i]);
                let mut j = i + 1;
                while j < n {
                    let c = bytes[j];
                    if c == b'\\' && j + 1 < n {
                        j += 1 + char_len_at(bytes, j + 1);
                        continue;
                    }
                    if c == b'"' {
                        j += 1;
                        break;
                    }
                    j += char_len_at(bytes, j);
                }
                blank_preserving_newlines(&src[i..j], &mut out);
                i = j;
                copy_from = i;
            }
            _ => {
                i += 1;
            }
        }
    }
    out.push_str(&src[copy_from..]);
    out
}

fn find_attr_end(clean: &[u8], hash_pos: usize) -> Option<usize> {
    let n = clean.len();
    let mut j = hash_pos + 1;
    while j < n && clean[j].is_ascii_whitespace() {
        j += 1;
    }
    if j < n && clean[j] == b'!' {
        return None;
    }
    if j >= n || clean[j] != b'[' {
        return None;
    }
    let mut depth = 1usize;
    j += 1;
    while j < n && depth > 0 {
        if clean[j] == b'[' {
            depth += 1;
        } else if clean[j] == b']' {
            depth -= 1;
        }
        j += 1;
    }
    if depth == 0 { Some(j) } else { None }
}

fn split_top_level_paren_commas(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, &ch) in bytes.iter().enumerate() {
        match ch {
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    return Vec::new();
                }
                depth -= 1;
            }
            b',' if depth == 0 => {
                parts.push(&text[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Vec::new();
    }
    parts.push(&text[start..]);
    parts
}

fn is_cfg_test_attr(attr_text: &str) -> bool {
    let mut compact = String::with_capacity(attr_text.len());
    for ch in attr_text.chars() {
        if !ch.is_whitespace() {
            compact.push(ch);
        }
    }
    if compact == "#[cfg(test)]" {
        return true;
    }
    if let Some(inner) = compact
        .strip_prefix("#[cfg(all(")
        .and_then(|s| s.strip_suffix("))]"))
    {
        return split_top_level_paren_commas(inner)
            .iter()
            .any(|p| p.trim() == "test");
    }
    false
}

fn skip_ws_and_attrs(clean: &[u8], mut pos: usize) -> usize {
    let n = clean.len();
    while pos < n {
        while pos < n && clean[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos < n
            && clean[pos] == b'#'
            && let Some(attr_end) = find_attr_end(clean, pos)
        {
            pos = attr_end;
            continue;
        }
        break;
    }
    pos
}

fn skip_visibility(clean: &[u8], pos: usize) -> usize {
    let n = clean.len();
    if clean[pos..].starts_with(b"pub") && (pos + 3 >= n || !is_ident_byte(clean[pos + 3])) {
        let mut j = pos + 3;
        while j < n && clean[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < n && clean[j] == b'(' {
            let mut depth = 1usize;
            j += 1;
            while j < n && depth > 0 {
                if clean[j] == b'(' {
                    depth += 1;
                } else if clean[j] == b')' {
                    depth -= 1;
                }
                j += 1;
            }
            while j < n && clean[j].is_ascii_whitespace() {
                j += 1;
            }
        }
        return j;
    }
    pos
}

fn find_matching_brace(clean: &[u8], open_pos: usize) -> usize {
    let n = clean.len();
    let mut depth = 1usize;
    let mut k = open_pos + 1;
    while k < n && depth > 0 {
        if clean[k] == b'{' {
            depth += 1;
        } else if clean[k] == b'}' {
            depth -= 1;
        }
        k += 1;
    }
    k
}

fn match_mod_header(bytes: &[u8], pos: usize) -> Option<(usize, usize, usize)> {
    let n = bytes.len();
    if !bytes[pos..].starts_with(b"mod") || pos + 3 >= n || !bytes[pos + 3].is_ascii_whitespace() {
        return None;
    }
    let mut j = pos + 3;
    while j < n && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j >= n || !is_ident_start(bytes[j]) {
        return None;
    }
    let name_start = j;
    j += 1;
    while j < n && is_ident_byte(bytes[j]) {
        j += 1;
    }
    let name_end = j;
    while j < n && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    Some((name_start, name_end, j))
}

fn match_cfg_test_fn_kw(bytes: &[u8], mut pos: usize) -> bool {
    let n = bytes.len();
    loop {
        if bytes[pos..].starts_with(b"async") {
            let mut j = pos + 5;
            if j < n && bytes[j].is_ascii_whitespace() {
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                pos = j;
                continue;
            }
        } else if bytes[pos..].starts_with(b"const") {
            let mut j = pos + 5;
            if j < n && bytes[j].is_ascii_whitespace() {
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                pos = j;
                continue;
            }
        } else if bytes[pos..].starts_with(b"unsafe") {
            let mut j = pos + 6;
            if j < n && bytes[j].is_ascii_whitespace() {
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                pos = j;
                continue;
            }
        }
        break;
    }
    bytes[pos..].starts_with(b"fn") && (pos + 2 >= n || !is_ident_byte(bytes[pos + 2]))
}

fn find_byte(bytes: &[u8], needle: u8, start: usize) -> Option<usize> {
    bytes[start..]
        .iter()
        .position(|&b| b == needle)
        .map(|rel| start + rel)
}

fn strip_cfg_test_items(clean: String) -> String {
    if !clean.contains("cfg") || !clean.contains("test") {
        return clean;
    }
    let bytes = clean.as_bytes();
    let n = bytes.len();
    let mut owned: Option<Vec<u8>> = None;
    let mut i = 0usize;
    while let Some(h) = find_byte(bytes, b'#', i) {
        let Some(attr_end) = find_attr_end(bytes, h) else {
            i = h + 1;
            continue;
        };
        if is_cfg_test_attr(&clean[h..attr_end]) {
            let pos = skip_visibility(bytes, skip_ws_and_attrs(bytes, attr_end));
            if let Some((_, _, after)) = match_mod_header(bytes, pos) {
                if after < n && bytes[after] == b';' {
                    let buf = owned.get_or_insert_with(|| bytes.to_vec());
                    mask_span_ascii(buf, h, after + 1);
                    i = after + 1;
                    continue;
                }
                if after < n && bytes[after] == b'{' {
                    let end_pos = find_matching_brace(bytes, after);
                    let buf = owned.get_or_insert_with(|| bytes.to_vec());
                    mask_span_ascii(buf, h, end_pos);
                    i = end_pos;
                    continue;
                }
            } else if bytes[pos..].starts_with(b"use")
                && (pos + 3 >= n || !is_ident_byte(bytes[pos + 3]))
            {
                if let Some(semi) = find_byte(bytes, b';', pos) {
                    let buf = owned.get_or_insert_with(|| bytes.to_vec());
                    mask_span_ascii(buf, h, semi + 1);
                    i = semi + 1;
                    continue;
                }
            } else if match_cfg_test_fn_kw(bytes, pos) {
                let brace = find_byte(bytes, b'{', pos);
                let semi = find_byte(bytes, b';', pos);
                if let Some(bpos) = brace
                    && semi.is_none_or(|spos| bpos < spos)
                {
                    let end_pos = find_matching_brace(bytes, bpos);
                    let buf = owned.get_or_insert_with(|| bytes.to_vec());
                    mask_span_ascii(buf, h, end_pos);
                    i = end_pos;
                    continue;
                }
            }
        }
        i = attr_end;
    }
    match owned {
        Some(buf) => String::from_utf8(buf).unwrap_or(clean),
        None => clean,
    }
}

fn match_item_prefix(bytes: &[u8], pos: usize) -> Option<usize> {
    if pos > 0 {
        let prev = bytes[pos - 1];
        if is_ident_byte(prev) || prev == b'#' || prev == b'.' {
            return None;
        }
        if pos >= 2 && prev == b':' && bytes[pos - 2] == b':' {
            return None;
        }
    }
    let n = bytes.len();
    if bytes[pos..].starts_with(b"pub") {
        let mut j = pos + 3;
        if j < n && bytes[j].is_ascii_whitespace() {
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < n && bytes[j] == b'(' {
                let Some(close) = find_byte(bytes, b')', j + 1) else {
                    return Some(pos);
                };
                j = close + 1;
                if j >= n || !bytes[j].is_ascii_whitespace() {
                    return Some(pos);
                }
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
            }
            return Some(j);
        }
        if j < n && bytes[j] == b'(' {
            let Some(close) = find_byte(bytes, b')', j + 1) else {
                return Some(pos);
            };
            j = close + 1;
            if j >= n || !bytes[j].is_ascii_whitespace() {
                return Some(pos);
            }
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            return Some(j);
        }
    }
    Some(pos)
}

fn parse_mod_items(prod: &str) -> (Vec<(usize, String)>, Vec<(usize, usize, String)>) {
    let bytes = prod.as_bytes();
    let n = bytes.len();
    let mut decls = Vec::new();
    let mut inlines = Vec::new();
    let mut i = 0usize;
    while i < n {
        if bytes[i] == b'm' || bytes[i] == b'p' {
            let mut candidates = [None, None];
            if bytes[i] == b'p' {
                if let Some(kw_pos) = match_item_prefix(bytes, i)
                    && kw_pos != i
                {
                    candidates[0] = Some(kw_pos);
                }
            } else if match_item_prefix(bytes, i).is_some() {
                candidates[0] = Some(i);
            }
            if let Some(kw_pos) = candidates[0]
                && let Some((ns, ne, after)) = match_mod_header(bytes, kw_pos)
                && after < n
            {
                if bytes[after] == b';' {
                    decls.push((i, prod[ns..ne].to_string()));
                    i = after + 1;
                    continue;
                }
                if bytes[after] == b'{' {
                    let end_pos = find_matching_brace(bytes, after);
                    inlines.push((after, end_pos, prod[ns..ne].to_string()));
                    i = after + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    inlines.sort_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
    (decls, inlines)
}

fn effective_module_at(
    base_mod: &[String],
    inline_spans: &[(usize, usize, String)],
    offset: usize,
) -> Vec<String> {
    if inline_spans.is_empty() {
        return base_mod.to_vec();
    }
    let mut out: Option<Vec<String>> = None;
    for (start, end, name) in inline_spans {
        if *start < offset && offset < *end {
            out.get_or_insert_with(|| base_mod.to_vec())
                .push(name.clone());
        }
    }
    out.unwrap_or_else(|| base_mod.to_vec())
}

fn split_top_level_commas(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, &ch) in bytes.iter().enumerate() {
        match ch {
            b'{' => depth += 1,
            b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&text[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn find_as_keyword(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    while i + 2 <= n {
        if bytes[i] == b'a'
            && bytes[i + 1] == b's'
            && (i == 0 || !is_ident_byte(bytes[i - 1]))
            && (i + 2 == n || !is_ident_byte(bytes[i + 2]))
        {
            return Some((i, i + 2));
        }
        i += 1;
    }
    None
}

fn expand_use_tree(
    tree: &str,
    prefix: &[String],
    mut is_abs: bool,
) -> Vec<(Vec<String>, bool, Option<String>)> {
    let mut s = tree.trim();
    if s.is_empty() {
        return Vec::new();
    }
    if prefix.is_empty()
        && let Some(rest) = s.strip_prefix("::")
    {
        is_abs = true;
        s = rest.trim();
    }
    if let Some(brace_idx) = s.find('{')
        && s.ends_with('}')
    {
        let mut head = s[..brace_idx].trim();
        if let Some(stripped) = head.strip_suffix("::") {
            head = stripped.trim();
        }
        let mut next_prefix = prefix.to_vec();
        if !head.is_empty() {
            for seg in head.split("::") {
                let seg = seg.trim();
                if !seg.is_empty() {
                    next_prefix.push(seg.to_string());
                }
            }
        }
        let inner = &s[brace_idx + 1..s.len() - 1];
        let mut out = Vec::new();
        for item in split_top_level_commas(inner) {
            out.extend(expand_use_tree(item, &next_prefix, is_abs));
        }
        return out;
    }
    let mut alias: Option<String> = None;
    if let Some((as_start, as_end)) = find_as_keyword(s) {
        let raw_alias = s[as_end..].trim();
        if is_ident_str(raw_alias) && raw_alias != "_" {
            alias = Some(raw_alias.to_string());
        }
        s = s[..as_start].trim();
    }
    let mut segs: Vec<String> = s
        .split("::")
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .map(str::to_string)
        .collect();
    if segs.is_empty() {
        return Vec::new();
    }
    if segs.len() == 1 && segs[0] == "self" {
        let Some(last) = prefix.last() else {
            return Vec::new();
        };
        let bound = alias.unwrap_or_else(|| last.clone());
        let bound_opt = is_ident_str(&bound).then_some(bound);
        return vec![(prefix.to_vec(), is_abs, bound_opt)];
    }
    let is_glob = segs.last().is_some_and(|last| last == "*");
    if is_glob {
        segs.pop();
    }
    let mut full = prefix.to_vec();
    full.extend(segs);
    if full.is_empty() {
        return Vec::new();
    }
    let bound_name = if is_glob {
        None
    } else if let Some(a) = alias {
        Some(a)
    } else {
        let cand = full.last().expect("non-empty").clone();
        is_ident_str(&cand).then_some(cand)
    };
    vec![(full, is_abs, bound_name)]
}

fn build_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, &b) in text.as_bytes().iter().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn line_number_at(line_starts: &[usize], offset: usize) -> usize {
    line_starts.partition_point(|&start| start <= offset)
}

fn read_text_lossy(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

fn read_cargo_crate_ident(crate_dir: &Path) -> String {
    let cargo_toml = crate_dir.join("Cargo.toml");
    if cargo_toml.is_file()
        && let Some(raw) = read_text_lossy(&cargo_toml)
    {
        let mut in_package = false;
        for raw_line in raw.lines() {
            if let Some(sec_name) = parse_section_header(raw_line) {
                in_package = sec_name == "package";
                continue;
            }
            if in_package && let Some(val) = parse_quoted_name(raw_line) {
                return normalize_crate_ident(&val);
            }
        }
    }
    let fallback = crate_dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    normalize_crate_ident(fallback)
}

fn parse_section_header(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
        && !inner.contains('[')
        && !inner.contains(']')
    {
        return Some(inner.trim());
    }
    None
}

fn parse_quoted_name(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("name")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    (end > 0).then_some(&rest[..end])
}

fn parse_dep_key(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let b = t.as_bytes();
    let mut i = 0usize;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'-') {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let mut j = i;
    while j < b.len() && b[j].is_ascii_whitespace() {
        j += 1;
    }
    (j < b.len() && b[j] == b'=').then_some(&t[..i])
}

fn discover_crates(target_dir: &Path, extra_roots: &[String]) -> BTreeMap<String, PathBuf> {
    let mut crates = BTreeMap::new();
    let mut search_parents = Vec::new();
    if !extra_roots.is_empty() {
        for rel in extra_roots {
            let cand = target_dir.join(rel);
            if cand.join("src").is_dir() {
                let ident = read_cargo_crate_ident(&cand);
                crates.insert(ident, cand);
            } else if cand.is_dir() {
                search_parents.push(cand);
            }
        }
    } else {
        for rel in CRATE_ROOT_PARENTS {
            let cand = target_dir.join(rel);
            if cand.is_dir() {
                search_parents.push(cand);
            }
        }
        if search_parents.is_empty() && target_dir.join("src").is_dir() {
            let ident = read_cargo_crate_ident(target_dir);
            crates.insert(ident, target_dir.to_path_buf());
        }
    }

    for parent in search_parents {
        let Ok(read_dir) = fs::read_dir(&parent) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = read_dir.filter_map(Result::ok).map(|e| e.path()).collect();
        entries.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        for entry in entries {
            let Ok(meta) = fs::symlink_metadata(&entry) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                continue;
            }
            if entry.join("src").is_dir() {
                let ident = read_cargo_crate_ident(&entry);
                crates.insert(ident, entry);
            }
        }
    }
    crates
}

fn module_segments_for_file(crate_ident: &str, src_dir: &Path, rs_file: &Path) -> Vec<String> {
    let rel = rs_file.strip_prefix(src_dir).expect("under src_dir");
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.len() == 1 && (parts[0] == "lib.rs" || parts[0] == "main.rs") {
        return vec![crate_ident.to_string()];
    }
    if parts.len() >= 2 && parts[0] == "bin" {
        let stem = Path::new(&parts[parts.len() - 1])
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        return vec![
            crate_ident.to_string(),
            "bin".to_string(),
            normalize_crate_ident(stem),
        ];
    }
    let mut out = vec![crate_ident.to_string()];
    if parts.last().is_some_and(|p| p == "mod.rs") {
        out.extend_from_slice(&parts[..parts.len() - 1]);
    } else {
        out.extend_from_slice(&parts[..parts.len() - 1]);
        let stem = Path::new(&parts[parts.len() - 1])
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        out.push(stem);
    }
    out
}

fn resolve_path_segments(
    segs: &[String],
    is_abs: bool,
    cur_mod: &[String],
    crate_ident: &str,
    known_crates: &BTreeSet<String>,
    known_modules: &BTreeSet<String>,
    declared_mods: &BTreeMap<Vec<String>, BTreeSet<String>>,
    local_aliases: &BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>>,
) -> Option<Vec<String>> {
    let head = segs.first()?;
    if head == "crate" {
        let mut out = vec![crate_ident.to_string()];
        out.extend_from_slice(&segs[1..]);
        return Some(out);
    }
    if head == "self" {
        let mut out = cur_mod.to_vec();
        out.extend_from_slice(&segs[1..]);
        return Some(out);
    }
    if head == "super" {
        let mut base = cur_mod.to_vec();
        let mut idx = 0usize;
        while idx < segs.len() && segs[idx] == "super" {
            if base.len() > 1 {
                base.pop();
            }
            idx += 1;
        }
        base.extend_from_slice(&segs[idx..]);
        return Some(base);
    }
    if !is_abs {
        let has_local_child = declared_mods
            .get(cur_mod)
            .is_some_and(|children| children.contains(head));
        let mut cand = cur_mod.join("::");
        cand.push_str("::");
        cand.push_str(head);
        if has_local_child || known_modules.contains(&cand) {
            let mut out = cur_mod.to_vec();
            out.extend_from_slice(segs);
            return Some(out);
        }
        if let Some(aliased) = local_aliases.get(cur_mod).and_then(|m| m.get(head)) {
            let mut out = aliased.clone();
            out.extend_from_slice(&segs[1..]);
            return Some(out);
        }
    }
    if known_crates.contains(head) || is_ws_crate_prefix(head) {
        return Some(segs.to_vec());
    }
    None
}

fn resolve_target_node(
    segs: &[String],
    is_abs: bool,
    cur_mod: &[String],
    crate_ident: &str,
    known_crates: &BTreeSet<String>,
    known_modules: &BTreeSet<String>,
    declared_mods: &BTreeMap<Vec<String>, BTreeSet<String>>,
    local_aliases: &BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>>,
) -> (Option<String>, Option<Vec<String>>) {
    let Some(resolved) = resolve_path_segments(
        segs,
        is_abs,
        cur_mod,
        crate_ident,
        known_crates,
        known_modules,
        declared_mods,
        local_aliases,
    ) else {
        return (None, None);
    };
    if resolved.is_empty() {
        return (None, None);
    }
    for end in (1..=resolved.len()).rev() {
        let cand = resolved[..end].join("::");
        if known_modules.contains(&cand) {
            return (Some(cand), Some(resolved));
        }
    }
    if known_crates.contains(&resolved[0]) || is_ws_crate_prefix(&resolved[0]) {
        return (Some(resolved[0].clone()), Some(resolved));
    }
    (None, Some(resolved))
}

fn parse_cargo_dependencies(
    crate_ident: &str,
    crate_dir: &Path,
    target_dir: &Path,
    known_crates: &BTreeSet<String>,
    edges: &mut BTreeSet<(String, String, String, usize)>,
    nodes: &mut BTreeSet<String>,
) {
    let cargo_toml = crate_dir.join("Cargo.toml");
    if !cargo_toml.is_file() {
        return;
    }
    let Ok(raw) = fs::read(&cargo_toml) else {
        return;
    };
    let raw = String::from_utf8_lossy(&raw);
    let rel_file = cargo_toml
        .strip_prefix(target_dir)
        .map(|p| normalize_posix_path(&p.to_string_lossy()))
        .unwrap_or_default();
    let mut in_deps = false;
    for (idx, raw_line) in raw.lines().enumerate() {
        let line_no = idx + 1;
        if let Some(sec_name) = parse_section_header(raw_line) {
            in_deps = sec_name == "dependencies" || sec_name.ends_with(".dependencies");
            let table_dep = if let Some(rest) = sec_name.strip_prefix("dependencies.") {
                Some(rest.split('.').next().unwrap_or("").trim())
            } else if let Some((_, rest)) = sec_name.split_once(".dependencies.") {
                Some(rest.split('.').next().unwrap_or("").trim())
            } else {
                None
            };
            if let Some(raw_dep) = table_dep
                && !raw_dep.is_empty()
            {
                let dep_ident = normalize_crate_ident(raw_dep.trim_matches(['"', '\'']));
                if dep_ident != crate_ident
                    && (known_crates.contains(&dep_ident) || is_ws_crate_prefix(&dep_ident))
                {
                    nodes.insert(dep_ident.clone());
                    edges.insert((
                        crate_ident.to_string(),
                        dep_ident,
                        rel_file.clone(),
                        line_no,
                    ));
                }
            }
            continue;
        }
        if !in_deps {
            continue;
        }
        if let Some(dep_raw) = parse_dep_key(raw_line) {
            let dep_ident = normalize_crate_ident(dep_raw);
            if dep_ident != crate_ident
                && (known_crates.contains(&dep_ident) || is_ws_crate_prefix(&dep_ident))
            {
                nodes.insert(dep_ident.clone());
                edges.insert((
                    crate_ident.to_string(),
                    dep_ident,
                    rel_file.clone(),
                    line_no,
                ));
            }
        }
    }
}

struct ParsedUse {
    line: usize,
    eff: Vec<String>,
    expanded: Vec<(Vec<String>, bool, Option<String>)>,
}

struct ParsedPath {
    line: usize,
    eff: Vec<String>,
    is_abs: bool,
    segs: Vec<String>,
}

struct ParsedFile {
    crate_ident: String,
    from_node: String,
    rel_file: String,
    declared_mods: BTreeMap<Vec<String>, BTreeSet<String>>,
    new_nodes: Vec<String>,
    uses: Vec<ParsedUse>,
    paths: Vec<ParsedPath>,
}

fn parse_use_stmts(
    prod: &str,
    mod_segs: &[String],
    line_starts: &[usize],
    inline_spans: &[(usize, usize, String)],
) -> (Vec<ParsedUse>, Vec<u8>) {
    let bytes = prod.as_bytes();
    let n = bytes.len();
    let mut uses = Vec::new();
    let mut masked: Option<Vec<u8>> = None;
    let mut i = 0usize;
    while i < n {
        if bytes[i] == b'u' || bytes[i] == b'p' {
            let kw_pos = if bytes[i] == b'p' {
                match match_item_prefix(bytes, i) {
                    Some(k) if k != i => k,
                    _ => {
                        i += 1;
                        continue;
                    }
                }
            } else {
                match match_item_prefix(bytes, i) {
                    Some(k) => k,
                    None => {
                        i += 1;
                        continue;
                    }
                }
            };
            if bytes[kw_pos..].starts_with(b"use")
                && kw_pos + 3 < n
                && bytes[kw_pos + 3].is_ascii_whitespace()
            {
                let mut j = kw_pos + 3;
                while j < n && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let tree_start = j;
                if let Some(semi) = find_byte(bytes, b';', tree_start)
                    && semi > tree_start
                {
                    let stmt_line = line_number_at(line_starts, i);
                    let eff = effective_module_at(mod_segs, inline_spans, i);
                    let expanded = expand_use_tree(&prod[tree_start..semi], &[], false);
                    uses.push(ParsedUse {
                        line: stmt_line,
                        eff,
                        expanded,
                    });
                    let buf = masked.get_or_insert_with(|| bytes.to_vec());
                    mask_span_ascii(buf, i, semi + 1);
                    i = semi + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    let non_use = masked.unwrap_or_else(|| blank_bytes_preserving_newlines(prod, 0, 0));
    (uses, non_use)
}

fn is_inline_path_head(seg: &str) -> bool {
    if matches!(seg, "crate" | "super" | "self") {
        return true;
    }
    let b = seg.as_bytes();
    !b.is_empty()
        && b[0].is_ascii_lowercase()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn parse_inline_paths(
    non_use: &[u8],
    mod_segs: &[String],
    line_starts: &[usize],
    inline_spans: &[(usize, usize, String)],
) -> Vec<ParsedPath> {
    let n = non_use.len();
    let mut paths = Vec::new();
    let mut i = 0usize;
    while i < n {
        let mut start = i;
        let is_abs = if non_use[i] == b':' && i + 1 < n && non_use[i + 1] == b':' {
            if i > 0 && (is_ident_byte(non_use[i - 1]) || non_use[i - 1] == b':') {
                i += 1;
                continue;
            }
            start = i;
            i += 2;
            true
        } else if non_use[i].is_ascii_lowercase() {
            if i > 0 && (is_ident_byte(non_use[i - 1]) || non_use[i - 1] == b':') {
                i += 1;
                continue;
            }
            false
        } else {
            i += 1;
            continue;
        };
        let seg0_start = i;
        if seg0_start >= n || !non_use[seg0_start].is_ascii_lowercase() {
            continue;
        }
        i += 1;
        while i < n
            && (non_use[i].is_ascii_lowercase()
                || non_use[i].is_ascii_digit()
                || non_use[i] == b'_')
        {
            i += 1;
        }
        let seg0 = std::str::from_utf8(&non_use[seg0_start..i]).unwrap_or("");
        if !is_inline_path_head(seg0) {
            continue;
        }
        let mut segs = vec![seg0.to_string()];
        while i + 2 < n
            && non_use[i] == b':'
            && non_use[i + 1] == b':'
            && is_ident_start(non_use[i + 2])
        {
            let s_start = i + 2;
            let mut j = s_start + 1;
            while j < n && is_ident_byte(non_use[j]) {
                j += 1;
            }
            segs.push(
                std::str::from_utf8(&non_use[s_start..j])
                    .unwrap_or("")
                    .to_string(),
            );
            i = j;
        }
        if segs.len() >= 2 {
            let eff = effective_module_at(mod_segs, inline_spans, start);
            let line = line_number_at(line_starts, start);
            paths.push(ParsedPath {
                line,
                eff,
                is_abs,
                segs,
            });
        }
    }
    paths
}

fn parse_single_file(
    crate_ident: &str,
    mod_segs: &[String],
    rs_file: &Path,
    target_dir: &Path,
) -> Option<ParsedFile> {
    let raw = read_text_lossy(rs_file)?;
    let rel_file = rs_file
        .strip_prefix(target_dir)
        .map(|p| normalize_posix_path(&p.to_string_lossy()))
        .unwrap_or_default();
    let stripped = lex_strip_rust(&raw);
    let prod = strip_cfg_test_items(stripped);
    let line_starts = build_line_starts(&prod);
    let (mod_decls, inline_spans) = parse_mod_items(&prod);

    let mut declared_mods: BTreeMap<Vec<String>, BTreeSet<String>> = BTreeMap::new();
    let mut new_nodes = Vec::new();
    for (pos, child_name) in mod_decls {
        let mut eff = effective_module_at(mod_segs, &inline_spans, pos);
        declared_mods
            .entry(eff.clone())
            .or_default()
            .insert(child_name.clone());
        eff.push(child_name);
        new_nodes.push(eff.join("::"));
    }
    for (start_pos, _, mod_name) in &inline_spans {
        let mut parent_eff = effective_module_at(mod_segs, &inline_spans, *start_pos);
        declared_mods
            .entry(parent_eff.clone())
            .or_default()
            .insert(mod_name.clone());
        parent_eff.push(mod_name.clone());
        new_nodes.push(parent_eff.join("::"));
    }

    let (uses, non_use) = parse_use_stmts(&prod, mod_segs, &line_starts, &inline_spans);
    let paths = parse_inline_paths(&non_use, mod_segs, &line_starts, &inline_spans);

    Some(ParsedFile {
        crate_ident: crate_ident.to_string(),
        from_node: mod_segs.join("::"),
        rel_file,
        declared_mods,
        new_nodes,
        uses,
        paths,
    })
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read_dir.filter_map(Result::ok) {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if !name_str.starts_with('.') {
                dirs.push(path);
            }
        } else if name_str.ends_with(".rs") && !ft.is_symlink() {
            files.push(path);
        }
    }
    dirs.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    out.extend(files);
    for d in dirs {
        walk_rs_files(&d, out);
    }
}

pub fn build_rust_module_graph(target_dir: &Path, extra_roots: &[String]) -> GraphPayload {
    let target_canon = fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let crates = discover_crates(&target_canon, extra_roots);
    let mut known_crates: BTreeSet<String> = crates.keys().cloned().collect();
    let mut nodes: BTreeSet<String> = BTreeSet::new();
    if crates.contains_key("af_policy") {
        known_crates.insert("tokio".to_string());
        known_crates.insert("rusqlite".to_string());
        known_crates.insert("std".to_string());
        for &n in POLICY_STD_NODES {
            nodes.insert(n.to_string());
        }
    }

    let mut file_records: Vec<(String, Vec<String>, PathBuf)> = Vec::new();
    for (crate_ident, crate_dir) in &crates {
        let src_dir = crate_dir.join("src");
        nodes.insert(crate_ident.clone());
        let mut rs_files = Vec::new();
        walk_rs_files(&src_dir, &mut rs_files);
        rs_files.sort();
        for rs_file in rs_files {
            let mod_segs = module_segments_for_file(crate_ident, &src_dir, &rs_file);
            nodes.insert(mod_segs.join("::"));
            for end in 1..mod_segs.len() {
                nodes.insert(mod_segs[..end].join("::"));
            }
            file_records.push((crate_ident.clone(), mod_segs, rs_file));
        }
    }

    let mut edges: BTreeSet<(String, String, String, usize)> = BTreeSet::new();
    for (crate_ident, crate_dir) in &crates {
        parse_cargo_dependencies(
            crate_ident,
            crate_dir,
            &target_canon,
            &known_crates,
            &mut edges,
            &mut nodes,
        );
    }

    let n_threads = thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(file_records.len().max(1));
    let chunk_size = file_records.len().div_ceil(n_threads).max(1);
    let mut parsed_files: Vec<Option<ParsedFile>> = Vec::with_capacity(file_records.len());
    if file_records.len() <= 32 || n_threads <= 1 {
        for (crate_ident, mod_segs, rs_file) in &file_records {
            parsed_files.push(parse_single_file(
                crate_ident,
                mod_segs,
                rs_file,
                &target_canon,
            ));
        }
    } else {
        let chunks: Vec<Vec<Option<ParsedFile>>> = thread::scope(|scope| {
            let handles: Vec<_> = file_records
                .chunks(chunk_size)
                .map(|chunk| {
                    let target_ref = &target_canon;
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .map(|(crate_ident, mod_segs, rs_file)| {
                                parse_single_file(crate_ident, mod_segs, rs_file, target_ref)
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        for chunk in chunks {
            parsed_files.extend(chunk);
        }
    }

    for pf in parsed_files.into_iter().flatten() {
        for n in pf.new_nodes {
            nodes.insert(n);
        }
        let mut local_aliases: BTreeMap<Vec<String>, BTreeMap<String, Vec<String>>> =
            BTreeMap::new();
        for u in pf.uses {
            for (expanded, is_abs, bound_name) in u.expanded {
                let (target, resolved) = resolve_target_node(
                    &expanded,
                    is_abs,
                    &u.eff,
                    &pf.crate_ident,
                    &known_crates,
                    &nodes,
                    &pf.declared_mods,
                    &local_aliases,
                );
                if let (Some(bn), Some(res)) = (bound_name, resolved) {
                    local_aliases
                        .entry(u.eff.clone())
                        .or_default()
                        .insert(bn, res);
                }
                if let Some(t) = target
                    && t != pf.from_node
                {
                    nodes.insert(t.clone());
                    edges.insert((pf.from_node.clone(), t, pf.rel_file.clone(), u.line));
                }
            }
        }
        for p in pf.paths {
            let (target, _) = resolve_target_node(
                &p.segs,
                p.is_abs,
                &p.eff,
                &pf.crate_ident,
                &known_crates,
                &nodes,
                &pf.declared_mods,
                &local_aliases,
            );
            if let Some(t) = target
                && t != pf.from_node
            {
                nodes.insert(t.clone());
                edges.insert((pf.from_node.clone(), t, pf.rel_file.clone(), p.line));
            }
        }
    }

    let sorted_edges = edges
        .into_iter()
        .map(|(from, to, file, line)| GraphEdge {
            from,
            to,
            file,
            line,
        })
        .collect();
    GraphPayload {
        schema_version: GRAPH_PROTOCOL_VERSION.to_string(),
        nodes: nodes.into_iter().collect(),
        edges: sorted_edges,
    }
}

pub fn format_graph_payload_sorted_json(payload: &GraphPayload) -> String {
    let mut out = String::with_capacity(payload.nodes.len() * 24 + payload.edges.len() * 110 + 64);
    out.push_str("{\"edges\":[");
    for (idx, e) in payload.edges.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"file\":");
        push_json_str(&mut out, &e.file);
        out.push_str(",\"from\":");
        push_json_str(&mut out, &e.from);
        out.push_str(",\"line\":");
        out.push_str(&e.line.to_string());
        out.push_str(",\"to\":");
        push_json_str(&mut out, &e.to);
        out.push('}');
    }
    out.push_str("],\"nodes\":[");
    for (idx, n) in payload.nodes.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_str(&mut out, n);
    }
    out.push_str("],\"schemaVersion\":");
    push_json_str(&mut out, &payload.schema_version);
    out.push('}');
    out
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c if c.is_ascii() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
}
