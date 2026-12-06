use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::Violation;
use crate::lexer::{Language, LexedFile, lex_source};
use crate::manifests::{TomlVal, extract_dep_ref, parse_toml};
use crate::repo_guards::ts_tok::{
    JsTok, TokKind, decl_rhs_range, decode_quoted_escapes, eval_static_str, find_expr_end,
    is_ident_tok, is_plain_template, matching_close, matching_open, split_top_level,
    strip_outer_parens, tokenize_js,
};
use crate::repo_guards::{
    RepoGuardRule as R, RepoGuardRules, read_source_lossy, walk_dir_skipping,
};
use crate::text::{is_word_end, is_word_start};

pub const BANNED_CARGO_WALL_CRATES: &[&str] = &[
    "chromiumoxide-stealth",
    "fantoccini-stealth",
    "headless-chrome-stealth",
    "thirtyfour-stealth",
    "undetected-chromedriver",
    "chaser-oxide",
    "spider-chrome",
    "spider-fingerprint",
    "cdp-stealth",
    "playwright-stealth",
    "puppeteer-stealth",
    "nodriver",
    "patchright",
    "camoufox",
    "cloakbrowser",
    "2captcha",
    "two-captcha",
    "twocaptcha",
    "captcha-oxide",
    "capsolver",
    "capsolver-rs",
    "anticaptcha",
    "anti-captcha",
    "capmonster",
    "capmonster-cloud",
    "nopecha",
    "deathbycaptcha",
    "rucaptcha",
    "azcaptcha",
    "nextcaptcha",
    "turnstile-solver",
    "recaptcha-solver",
    "hcaptcha-solver",
    "fingerprint-injector",
    "fingerprint-generator",
    "browser-fingerprint",
    "tls-fingerprint",
    "ja3-spoof",
    "impersonate-browser",
];

const SRC_SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".git",
    ".turbo",
    "drizzle",
    "target",
    "test",
    "tests",
    "e2e",
    "fixtures",
    "__tests__",
    "release",
    "release-test",
    ".stage",
];
const MANIFEST_SKIP_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    ".git",
    ".turbo",
    "drizzle",
    "target",
    "fixtures",
    "release",
    "release-test",
    ".stage",
];
const TEST_ONLY_DIRS: &[&str] = &["test", "tests", "e2e", "fixtures", "__tests__"];
const SELF_RUST_FILE: &str = "server-rs/crates/af-adr-lint/src/repo_guards/bot_walls.rs";

fn push_v(out: &mut Vec<Violation>, rule: R, path: &str, line: usize, msg: impl Into<String>) {
    out.push(Violation {
        rule: rule.as_str(),
        path: path.to_string(),
        line,
        message: msg.into(),
    });
}

fn has_tok(hay: &str, pipe_list: &str) -> bool {
    pipe_list.split('|').any(|k| hay.contains(k))
}

fn norm_cargo(name: &str) -> String {
    name.trim().to_ascii_lowercase().replace('_', "-")
}

pub fn is_banned_cargo_crate(name: &str) -> bool {
    let n = norm_cargo(name);
    if n.is_empty() {
        return false;
    }
    BANNED_CARGO_WALL_CRATES.contains(&n.as_str())
        || (n.contains("captcha")
            && has_tok(
                &n,
                "solve|anti|2captcha|two-captcha|capsolver|capmonster|nopecha|deathby|rucaptcha|azcaptcha|nextcaptcha|turnstile|recaptcha|hcaptcha|bypass",
            ))
        || (n.contains("stealth")
            && has_tok(
                &n,
                "chrom|browser|cdp|playwright|puppeteer|webdriver|driver|spider|fantoccini|thirtyfour",
            ))
        || (n.contains("undetected") && has_tok(&n, "chrom|driver|browser|webdriver"))
        || (n.contains("fingerprint") && has_tok(&n, "inject|spoof|fake|gen|browser|evas|stealth"))
}

fn banned_cargo_in_url(url: &str) -> Option<String> {
    let base = url
        .trim()
        .split(['?', '#'])
        .next()?
        .trim_end_matches(['/', '\\']);
    let tail = base.rsplit(['/', '\\']).next()?;
    let stem = tail.strip_suffix(".git").unwrap_or(tail);
    is_banned_cargo_crate(stem).then(|| norm_cargo(stem))
}

pub fn scan_cargo_toml_for_bot_walls(content: &str, rel: &str, out: &mut Vec<Violation>) {
    let parsed = parse_toml(content);
    let mut seen = BTreeSet::new();
    for sec in &parsed.sections {
        if let Some((dep, rest)) = extract_dep_ref(&sec.path)
            && rest.is_empty()
            && is_banned_cargo_crate(dep)
            && seen.insert((sec.line, norm_cargo(dep)))
        {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint Cargo dep {dep:?}");
            push_v(out, R::BotWallsCargoDeps, rel, sec.line, msg);
        }
    }
    for e in &parsed.entries {
        let Some((dep, rest)) = extract_dep_ref(&e.path) else {
            continue;
        };
        if is_banned_cargo_crate(dep) && seen.insert((e.start_line, norm_cargo(dep))) {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint Cargo dep {dep:?}");
            push_v(out, R::BotWallsCargoDeps, rel, e.start_line, msg);
        }
        if let TomlVal::Str(val) = &e.value {
            if rest == ["package"]
                && is_banned_cargo_crate(val)
                && seen.insert((e.start_line, norm_cargo(val)))
            {
                let msg =
                    format!("forbidden renamed stealth/CAPTCHA/fingerprint Cargo package {val:?}");
                push_v(out, R::BotWallsCargoDeps, rel, e.start_line, msg);
            } else if matches!(rest, [k] if k == "git" || k == "path")
                && let Some(c) = banned_cargo_in_url(val)
                && seen.insert((e.start_line, c))
            {
                let msg = format!("forbidden stealth/CAPTCHA/fingerprint Cargo source {val:?}");
                push_v(out, R::BotWallsCargoDeps, rel, e.start_line, msg);
            }
        }
    }
}

pub fn scan_cargo_lock_for_bot_walls(content: &str, rel: &str, out: &mut Vec<Violation>) {
    for e in &parse_toml(content).entries {
        let r: Vec<&str> = e.path.iter().map(String::as_str).collect();
        if r.as_slice() == ["package", "name"]
            && let TomlVal::Str(n) = &e.value
            && is_banned_cargo_crate(n)
        {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint crate {n:?} in Cargo.lock");
            push_v(out, R::BotWallsCargoDeps, rel, e.start_line, msg);
        } else if r.as_slice() == ["package", "source"]
            && let TomlVal::Str(s) = &e.value
            && let Some(n) = banned_cargo_in_url(s)
        {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint source {n:?} in Cargo.lock");
            push_v(out, R::BotWallsCargoDeps, rel, e.start_line, msg);
        }
    }
}

fn rust_needs_bot_wall_lex(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    has_tok(
        &lower,
        "captcha|stealth|undetected|fingerprint|chaser|spider|nodriver|patchright|camoufox|cloakbrowser|capsolver|capmonster|nopecha|turnstile|ja3|impersonate|automationcontrolled|enable-automation|navigator|webdriver|webgl|canvas|audiobuffer|analysernode|permissions|chrome|defineproperty|defineproperties|unmasked_vendor|unmasked_renderer|screen|globalthis|object|reflect|proxy|__definegetter__|window|concat|\\x|\\u{|\\\n|\\\r",
    ) || lower.contains('+')
}

pub fn scan_rust_source_for_bot_walls(source: &str, rel: &str, out: &mut Vec<Violation>) {
    if rel == SELF_RUST_FILE || !rust_needs_bot_wall_lex(source) {
        return;
    }
    let lex = lex_source(Language::Rust, source);
    let mut seen = BTreeSet::new();
    scan_rust_banned_imports(&lex, rel, &mut seen, out);
    let (mut has_excl, mut auto_lines) = (false, Vec::new());
    let mut check_str = |line: usize, text: &str, tag: &str| {
        if lex.is_line_in_test(line) {
            return;
        }
        if has_tok(
            text,
            "excludeSwitches|ignoreDefaultArgs|useAutomationExtension",
        ) {
            has_excl = true;
        }
        if text.contains("enable-automation") {
            auto_lines.push(line);
        }
        if text.contains("AutomationControlled") && seen.insert((line, "automation-flag")) {
            let msg = format!("forbidden Chromium AutomationControlled stealth switch{tag}");
            push_v(out, R::BotWallsRustCdpInjection, rel, line, msg);
        }
        if let Some(reason) = detect_embedded_js_stealth(text)
            && seen.insert((line, reason))
        {
            let msg =
                format!("forbidden Rust/CDP JS stealth or fingerprint override{tag} ({reason})");
            push_v(out, R::BotWallsRustCdpInjection, rel, line, msg);
        }
    };
    for lit in &lex.strings {
        check_str(lit.start_line, &decode_rust_str(&lit.raw, &lit.value), "");
    }
    for (line, joined) in collect_rust_concats(&lex) {
        check_str(line, &joined, " in concat!()");
    }
    if has_excl {
        for line in auto_lines {
            if seen.insert((line, "enable-automation")) {
                let msg = "forbidden Chromium enable-automation stealth switch suppression";
                push_v(out, R::BotWallsRustCdpInjection, rel, line, msg);
            }
        }
    }
}

fn scan_rust_banned_imports(
    lex: &LexedFile,
    rel: &str,
    seen: &mut BTreeSet<(usize, &'static str)>,
    out: &mut Vec<Violation>,
) {
    let (code, b, mut i) = (&lex.code_no_strings, lex.code_no_strings.as_bytes(), 0usize);
    let skip_ws = |mut p: usize| {
        while p < b.len() && b[p].is_ascii_whitespace() {
            p += 1;
        }
        p
    };
    while i < b.len() {
        let is_use = b[i..].starts_with(b"use")
            && is_word_start(b, i)
            && b.get(i + 3)
                .is_some_and(|&c| c.is_ascii_whitespace() || c == b'{' || c == b':');
        let is_ext = !is_use
            && b[i..].starts_with(b"extern")
            && is_word_start(b, i)
            && b.get(i + 6).is_some_and(u8::is_ascii_whitespace);
        if !is_use && !is_ext {
            i += 1;
            continue;
        }
        let mut cur = skip_ws(i + if is_use { 3 } else { 6 });
        if is_ext {
            if !b[cur..].starts_with(b"crate")
                || !b.get(cur + 5).is_some_and(u8::is_ascii_whitespace)
            {
                i += 6;
                continue;
            }
            cur = skip_ws(cur + 5);
        }
        let (start, mut end, mut depth) = (cur, cur, 0usize);
        while end < b.len() && !(b[end] == b';' && depth == 0) {
            if b[end] == b'{' {
                depth += 1;
            } else if b[end] == b'}' {
                depth = depth.saturating_sub(1);
            }
            end += 1;
        }
        if start < end {
            let trimmed = code[start..end].trim_start();
            let trimmed = trimmed
                .strip_prefix("::")
                .map(str::trim_start)
                .unwrap_or(trimmed);
            let off = end - trimmed.len();
            let mut items = Vec::new();
            if let Some(after) = trimmed.strip_prefix('{') {
                let (ab, mut s, mut d, mut j) = (after.as_bytes(), 0usize, 1usize, 0usize);
                while j < ab.len() && d > 0 {
                    if ab[j] == b'{' {
                        d += 1;
                    } else if ab[j] == b'}' {
                        d -= 1;
                        if d == 0 {
                            items.push((off + 1 + s, &after[s..j]));
                        }
                    } else if ab[j] == b',' && d == 1 {
                        items.push((off + 1 + s, &after[s..j]));
                        s = j + 1;
                    }
                    j += 1;
                }
            } else {
                items.push((off, trimmed));
            }
            for (raw_off, raw) in items {
                let t = raw.trim_start();
                let seg_off = raw_off + (raw.len() - t.len());
                let seg = t.strip_prefix("::").unwrap_or(t).trim_start();
                let seg = seg.strip_prefix("r#").unwrap_or(seg);
                let id_len = seg
                    .bytes()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
                    .count();
                let line = lex.line_of_offset(seg_off);
                if id_len > 0
                    && !lex.is_line_in_test(line)
                    && is_banned_cargo_crate(&seg[..id_len])
                    && seen.insert((line, "crate-import"))
                {
                    let msg = format!(
                        "forbidden stealth/CAPTCHA/fingerprint Rust import {:?}",
                        &seg[..id_len]
                    );
                    push_v(out, R::BotWallsRustCdpInjection, rel, line, msg);
                }
            }
        }
        i = (end + 1).min(b.len());
    }
}

fn decode_rust_str(raw: &str, value: &str) -> String {
    if ["r\"", "r#", "br\"", "br#", "cr\"", "cr#"]
        .iter()
        .any(|p| raw.starts_with(p))
    {
        return value.to_string();
    }
    decode_quoted_escapes(value, true)
}

fn collect_rust_concats(lex: &LexedFile) -> Vec<(usize, String)> {
    let (code, bytes, mut out, mut pos) = (
        &lex.code_no_strings,
        lex.code_no_strings.as_bytes(),
        Vec::new(),
        0usize,
    );
    while let Some(rel) = code[pos..].find("concat") {
        let start = pos + rel;
        pos = start + 6;
        if !is_word_start(bytes, start) || !is_word_end(bytes, pos) {
            continue;
        }
        let mut cur = pos;
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        if bytes.get(cur) != Some(&b'!') {
            continue;
        }
        cur += 1;
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        let (ob, cb) = match bytes.get(cur) {
            Some(b'(') => (b'(', b')'),
            Some(b'[') => (b'[', b']'),
            Some(b'{') => (b'{', b'}'),
            _ => continue,
        };
        let (body_start, mut depth) = (cur + 1, 1usize);
        cur = body_start;
        while cur < bytes.len() && depth > 0 {
            if bytes[cur] == ob {
                depth += 1;
            } else if bytes[cur] == cb {
                depth -= 1;
            }
            cur += 1;
        }
        if depth == 0 {
            let joined: String = lex
                .strings
                .iter()
                .filter(|l| l.start_byte >= body_start && l.end_byte < cur)
                .map(|l| decode_rust_str(&l.raw, &l.value))
                .collect();
            if !joined.is_empty() {
                out.push((lex.line_of_offset(start), joined));
            }
        }
    }
    out
}

fn detect_embedded_js_stealth(text: &str) -> Option<&'static str> {
    detect_embedded_js_stealth_depth(text, 0)
}

fn detect_embedded_js_stealth_depth(text: &str, depth: u8) -> Option<&'static str> {
    if depth > 2 {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if !has_tok(
        &lower,
        "navigator|webdriver|webgl|canvas|audiobuffer|analysernode|permissions|chrome|defineproperty|defineproperties|unmasked_vendor|unmasked_renderer|screen|globalthis|object|reflect|proxy|__definegetter__|window|automationcontrolled",
    ) && !lower.contains('+')
    {
        return None;
    }
    let lex = lex_source(Language::TsJs { is_jsx: false }, text);
    let toks = tokenize_js(&lex);
    let src = &lex.normalized_source;
    if let Some((_, r)) = scan_js_stealth(&toks, src, true).into_iter().next() {
        return Some(r);
    }
    let mut consumed_tpl = vec![false; toks.len()];
    let mut i = 0usize;
    while i < toks.len() {
        let mut inner_opt: Option<String> = None;
        if matches!(&toks[i].kind, TokKind::Template(_))
            && !is_plain_template(&toks[i], src)
            && !consumed_tpl[i]
        {
            let (mut joined, mut j, mut d) = (String::new(), i, 0usize);
            while j < toks.len() {
                match &toks[j].kind {
                    TokKind::Template(s) if d == 0 => {
                        consumed_tpl[j] = true;
                        joined.push_str(s);
                        if src.as_bytes().get(toks[j].end.saturating_sub(1)) == Some(&b'`') {
                            break;
                        }
                        joined.push_str(" _ ");
                    }
                    TokKind::Punct(b'{') => d += 1,
                    TokKind::Punct(b'}') => d = d.saturating_sub(1),
                    _ => {}
                }
                j += 1;
            }
            inner_opt = Some(joined);
            i += 1;
        } else if matches!(&toks[i].kind, TokKind::Str(_) | TokKind::Template(_))
            && !consumed_tpl[i]
            && toks
                .get(i + 1)
                .is_some_and(|t| t.kind == TokKind::Punct(b'+'))
        {
            let mut end = i + 1;
            while end + 1 < toks.len()
                && toks[end].kind == TokKind::Punct(b'+')
                && matches!(&toks[end + 1].kind, TokKind::Str(_) | TokKind::Template(_))
            {
                end += 2;
            }
            inner_opt = eval_static_str(&toks[i..end], src);
            i = end;
        } else {
            if !consumed_tpl[i]
                && let TokKind::Str(s) | TokKind::Template(s) = &toks[i].kind
            {
                inner_opt = Some(s.clone());
            }
            i += 1;
        }
        if let Some(sub) = inner_opt {
            if sub.contains("AutomationControlled") {
                return Some("AutomationControlled");
            }
            if let Some(r) = detect_embedded_js_stealth_depth(&sub, depth + 1) {
                return Some(r);
            }
        }
    }
    None
}

fn delete_operand_end(toks: &[JsTok], start: usize) -> usize {
    let limit = find_expr_end(toks, start);
    let mut d = 0usize;
    for (idx, tok) in toks.iter().enumerate().take(limit).skip(start) {
        match tok.kind {
            TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
            TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
            TokKind::Punct(b'&' | b'|' | b'?' | b':' | b'=' | b'!' | b'<' | b'>') if d == 0 => {
                return idx;
            }
            _ => {}
        }
    }
    limit
}

fn scan_js_stealth(toks: &[JsTok], src: &str, embedded: bool) -> Vec<(usize, &'static str)> {
    let mut aliases: BTreeSet<String> = BTreeSet::from(["navigator".to_string()]);
    for i in 0..toks.len() {
        if matches!(&toks[i].kind, TokKind::Ident(k) if matches!(k.as_str(), "const" | "let" | "var"))
        {
            let mut cur = i + 1;
            while cur < toks.len() {
                let Some(TokKind::Ident(name)) = toks.get(cur).map(|t| &t.kind) else {
                    break;
                };
                if toks
                    .get(cur + 1)
                    .is_some_and(|t| t.kind == TokKind::Punct(b','))
                {
                    cur += 2;
                    continue;
                }
                let Some((rs, re)) = decl_rhs_range(toks, cur + 1) else {
                    break;
                };
                if is_nav_target(&toks[rs..re], &aliases, src) {
                    aliases.insert(name.clone());
                }
                if toks.get(re).is_some_and(|t| t.kind == TokKind::Punct(b',')) {
                    cur = re + 1;
                } else {
                    break;
                }
            }
        }
    }
    let mut hits = Vec::new();
    for i in 0..toks.len() {
        if toks[i].kind == TokKind::Punct(b'(')
            && let Some(close) = matching_close(toks, i)
        {
            if let Some((rs, recv, prop)) = i
                .checked_sub(1)
                .and_then(|e| extract_member_lhs(toks, e, src))
                && prop == "__defineGetter__"
                && is_nav_target(recv, &aliases, src)
            {
                hits.push((toks[rs].offset, "navigator __defineGetter__ override"));
            }
            if let Some((cs, obj, prop)) = extract_obj_prop_before(toks, i, src) {
                let args = split_top_level(&toks[i + 1..close], b',');
                if (obj == "Object" || obj == "Reflect")
                    && prop == "defineProperty"
                    && args.len() >= 2
                {
                    let key = eval_static_str(args[1], src);
                    if is_nav_target(args[0], &aliases, src)
                        && (embedded || key.as_deref() == Some("webdriver"))
                    {
                        hits.push((toks[cs].offset, "navigator.webdriver defineProperty"));
                    } else if is_fp_proto(args[0]) {
                        hits.push((toks[cs].offset, "fingerprint prototype defineProperty"));
                    } else if strip_outer_parens(args[0]).len() == 1
                        && is_ident_tok(strip_outer_parens(args[0]).first(), "window")
                        && key.as_deref() == Some("chrome")
                    {
                        hits.push((toks[cs].offset, "window.chrome spoof"));
                    }
                } else if obj == "Object"
                    && prop == "defineProperties"
                    && args.len() >= 2
                    && is_nav_target(args[0], &aliases, src)
                    && (embedded || obj_has_key(args[1], "webdriver", src))
                {
                    hits.push((toks[cs].offset, "navigator.webdriver defineProperties"));
                } else if obj == "Reflect"
                    && prop == "set"
                    && args.len() >= 2
                    && is_nav_target(args[0], &aliases, src)
                    && (embedded || eval_static_str(args[1], src).as_deref() == Some("webdriver"))
                {
                    hits.push((toks[cs].offset, "Reflect.set navigator override"));
                }
            }
        }
        if is_ident_tok(Some(&toks[i]), "Proxy")
            && i > 0
            && is_ident_tok(toks.get(i - 1), "new")
            && toks.get(i + 1).map(|t| &t.kind) == Some(&TokKind::Punct(b'('))
            && let Some(close) = matching_close(toks, i + 1)
            && split_top_level(&toks[i + 2..close], b',')
                .first()
                .is_some_and(|a| is_nav_target(a, &aliases, src))
        {
            hits.push((toks[i - 1].offset, "new Proxy(navigator) spoof"));
        }
        if toks[i].kind == TokKind::Punct(b'=')
            && i > 0
            && !matches!(
                toks.get(i + 1).map(|t| &t.kind),
                Some(TokKind::Punct(b'=') | TokKind::Arrow)
            )
            && !matches!(toks[i - 1].kind, TokKind::Punct(b'=' | b'!' | b'<' | b'>'))
            && let Some((ls, recv, prop)) = extract_member_lhs(toks, i - 1, src)
        {
            if (prop == "webdriver" || prop == "__proto__") && is_nav_target(recv, &aliases, src) {
                hits.push((toks[ls].offset, "navigator.webdriver assignment"));
            } else if is_fp_member(recv, &prop, &aliases, src) {
                hits.push((toks[ls].offset, "fingerprint prototype assignment"));
            }
        }
        if is_ident_tok(Some(&toks[i]), "delete") {
            let end = delete_operand_end(toks, i + 1);
            if end > i + 1
                && let Some((_, recv, prop)) = extract_member_lhs(toks, end - 1, src)
                && prop == "webdriver"
                && is_nav_target(recv, &aliases, src)
            {
                hits.push((toks[i].offset, "delete navigator.webdriver"));
            }
        }
        if matches!(&toks[i].kind, TokKind::Ident(id) if id == "UNMASKED_VENDOR_WEBGL" || id == "UNMASKED_RENDERER_WEBGL")
            && toks.iter().any(|t| is_ident_tok(Some(t), "getParameter"))
        {
            hits.push((toks[i].offset, "WebGL vendor/renderer fingerprint spoof"));
        }
    }
    hits
}

fn is_nav_target(slice: &[JsTok], aliases: &BTreeSet<String>, src: &str) -> bool {
    let s = strip_outer_parens(slice);
    if s.len() == 1
        && let TokKind::Ident(id) = &s[0].kind
    {
        return aliases.contains(id);
    }
    if s.len() >= 5
        && is_ident_tok(s.first(), "Object")
        && s[1].kind == TokKind::Punct(b'.')
        && is_ident_tok(s.get(2), "getPrototypeOf")
        && s[3].kind == TokKind::Punct(b'(')
        && matching_close(s, 3) == Some(s.len() - 1)
    {
        return is_nav_target(&s[4..s.len() - 1], aliases, src);
    }
    if !s.is_empty()
        && let Some((_, recv, prop)) = extract_member_lhs(s, s.len() - 1, src)
    {
        return prop == "navigator"
            || (prop == "prototype" && recv.len() == 1 && is_ident_tok(recv.first(), "Navigator"))
            || ((prop == "prototype" || prop == "__proto__") && is_nav_target(recv, aliases, src));
    }
    false
}

fn is_fp_proto(slice: &[JsTok]) -> bool {
    let s = strip_outer_parens(slice);
    (s.len() == 1 && is_ident_tok(s.first(), "screen"))
        || (s.len() == 3
            && s[1].kind == TokKind::Punct(b'.')
            && is_ident_tok(s.get(2), "prototype")
            && matches!(
                &s[0].kind,
                TokKind::Ident(c) if "WebGLRenderingContext|WebGL2RenderingContext|HTMLCanvasElement|CanvasRenderingContext2D|AudioBuffer|AnalyserNode|Permissions|Screen".split('|').any(|k| k == c)
            ))
}

fn is_fp_member(recv: &[JsTok], prop: &str, aliases: &BTreeSet<String>, src: &str) -> bool {
    let r = strip_outer_parens(recv);
    if r.len() == 1 && is_ident_tok(r.first(), "window") && prop == "chrome" {
        return true;
    }
    if prop == "query"
        && !r.is_empty()
        && let Some((_, parent, pp)) = extract_member_lhs(r, r.len() - 1, src)
        && pp == "permissions"
        && is_nav_target(parent, aliases, src)
    {
        return true;
    }
    r.len() == 3
        && r[1].kind == TokKind::Punct(b'.')
        && is_ident_tok(r.get(2), "prototype")
        && matches!(
            &r[0].kind,
            TokKind::Ident(c) if matches!(
                (c.as_str(), prop),
                ("WebGLRenderingContext" | "WebGL2RenderingContext", "getParameter")
                    | ("HTMLCanvasElement", "toDataURL" | "toBlob")
                    | ("CanvasRenderingContext2D", "getImageData")
                    | ("AudioBuffer", "getChannelData")
                    | ("AnalyserNode", "getFloatFrequencyData")
                    | ("Permissions", "query")
            )
        )
}

fn extract_obj_prop_before(
    toks: &[JsTok],
    open: usize,
    src: &str,
) -> Option<(usize, String, String)> {
    if open < 3 {
        return None;
    }
    let (prop, oi) = if toks[open - 1].kind == TokKind::Punct(b']') {
        let bo = matching_open(toks, open - 1)?;
        (
            eval_static_str(&toks[bo + 1..open - 1], src)?,
            bo.checked_sub(1)?,
        )
    } else if let TokKind::Ident(p) = &toks[open - 1].kind
        && matches!(
            toks[open - 2].kind,
            TokKind::Punct(b'.') | TokKind::OptChain
        )
    {
        (p.clone(), open - 3)
    } else {
        return None;
    };
    let TokKind::Ident(obj) = &toks[oi].kind else {
        return None;
    };
    Some((oi, obj.clone(), prop))
}

fn extract_member_lhs<'a>(
    toks: &'a [JsTok],
    end: usize,
    src: &str,
) -> Option<(usize, &'a [JsTok], String)> {
    let (prop, re) = if toks.get(end)?.kind == TokKind::Punct(b']') {
        let bo = matching_open(toks, end)?;
        (
            eval_static_str(&toks[bo + 1..end], src)?,
            bo.checked_sub(1)?,
        )
    } else if let TokKind::Ident(p) = &toks.get(end)?.kind
        && end >= 2
        && matches!(toks[end - 1].kind, TokKind::Punct(b'.') | TokKind::OptChain)
    {
        (p.clone(), end - 2)
    } else {
        return None;
    };
    let start = member_start(toks, re)?;
    Some((start, &toks[start..=re], prop))
}

fn member_start(toks: &[JsTok], mut idx: usize) -> Option<usize> {
    loop {
        if matches!(toks[idx].kind, TokKind::Punct(b')' | b']')) {
            idx = matching_open(toks, idx)?;
            if idx > 0
                && matches!(
                    toks[idx - 1].kind,
                    TokKind::Ident(_) | TokKind::Punct(b')' | b']')
                )
            {
                idx -= 1;
                continue;
            }
            return Some(idx);
        }
        if matches!(toks[idx].kind, TokKind::Ident(_)) {
            if idx >= 2 && matches!(toks[idx - 1].kind, TokKind::Punct(b'.') | TokKind::OptChain) {
                idx -= 2;
                continue;
            }
            return Some(idx);
        }
        return None;
    }
}

fn obj_has_key(slice: &[JsTok], target: &str, src: &str) -> bool {
    let s = strip_outer_parens(slice);
    let Some(close) = (s.first().is_some_and(|t| t.kind == TokKind::Punct(b'{')))
        .then(|| matching_close(s, 0))
        .flatten()
    else {
        return false;
    };
    for prop in split_top_level(&s[1..close], b',') {
        if prop.len() == 1 && is_ident_tok(prop.first(), target) {
            return true;
        }
        let mut d = 0usize;
        if let Some(colon) = prop.iter().position(|t| {
            match t.kind {
                TokKind::Punct(b'(' | b'{' | b'[') => d += 1,
                TokKind::Punct(b')' | b'}' | b']') => d = d.saturating_sub(1),
                TokKind::Punct(b':') if d == 0 => return true,
                _ => {}
            }
            false
        }) {
            let key = &prop[..colon];
            if key.len() == 1
                && matches!(&key[0].kind, TokKind::Ident(k) | TokKind::Str(k) if k == target)
            {
                return true;
            }
            if key.len() >= 2
                && key[0].kind == TokKind::Punct(b'[')
                && key[key.len() - 1].kind == TokKind::Punct(b']')
                && eval_static_str(&key[1..key.len() - 1], src).as_deref() == Some(target)
            {
                return true;
            }
        }
    }
    false
}

fn has_skipped_dir(rel: &str, skip: &[&str]) -> bool {
    Path::new(rel)
        .parent()
        .into_iter()
        .flat_map(|p| p.components())
        .any(|c| c.as_os_str().to_str().is_some_and(|s| skip.contains(&s)))
}

pub(crate) fn scan_changed_file_for_bot_walls(rel: &str, content: &str, out: &mut Vec<Violation>) {
    scan_file_with_rules(rel, content, &RepoGuardRules::all(), true, out);
}

fn scan_file_with_rules(
    rel: &str,
    content: &str,
    rules: &RepoGuardRules,
    check_skip_dirs: bool,
    out: &mut Vec<Violation>,
) {
    let Some(name) = Path::new(rel).file_name().and_then(|n| n.to_str()) else {
        return;
    };
    match name {
        "Cargo.toml" if rules.is_enabled(R::BotWallsCargoDeps) => {
            if !check_skip_dirs || !has_skipped_dir(rel, MANIFEST_SKIP_DIRS) {
                scan_cargo_toml_for_bot_walls(content, rel, out);
            }
        }
        "Cargo.lock" if rules.is_enabled(R::BotWallsCargoDeps) => {
            if !check_skip_dirs || !has_skipped_dir(rel, MANIFEST_SKIP_DIRS) {
                scan_cargo_lock_for_bot_walls(content, rel, out);
            }
        }
        _ if rel.ends_with(".rs")
            && rules.is_enabled(R::BotWallsRustCdpInjection)
            && !has_skipped_dir(
                rel,
                if check_skip_dirs {
                    SRC_SKIP_DIRS
                } else {
                    TEST_ONLY_DIRS
                },
            ) =>
        {
            scan_rust_source_for_bot_walls(content, rel, out);
        }
        _ => {}
    }
}

pub(crate) fn scan_bot_walls_in_repo(
    repo_root: &Path,
    staged_only: bool,
    staged: &BTreeSet<String>,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) -> Result<(), String> {
    if rules.is_enabled(R::BotWallsCargoDeps) {
        for top in ["Cargo.toml", "Cargo.lock"] {
            let p = repo_root.join(top);
            if (!staged_only || staged.contains(top))
                && fs::symlink_metadata(&p).is_ok_and(|m| m.is_file())
                && let Some(s) = read_source_lossy(&p)?
            {
                scan_file_with_rules(top, &s, rules, false, out);
            }
        }
    }
    if rules.is_enabled(R::BotWallsCargoDeps) || rules.is_enabled(R::BotWallsRustCdpInjection) {
        for sub in ["crates", "server-rs", "experiments", "design", "tools"] {
            let dir = repo_root.join(sub);
            if !dir.is_dir() {
                continue;
            }
            let mut found = Vec::new();
            walk_dir_skipping(&dir, repo_root, MANIFEST_SKIP_DIRS, &mut found)?;
            for (full, rel) in found {
                if (!staged_only || staged.contains(&rel))
                    && let Some(s) = read_source_lossy(&full)?
                {
                    scan_file_with_rules(&rel, &s, rules, false, out);
                }
            }
        }
    }
    Ok(())
}
