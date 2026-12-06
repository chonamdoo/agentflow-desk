use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::Violation;
use crate::lexer::{Language, LexedFile, lex_source};
use crate::manifests::{TomlVal, extract_dep_ref, parse_toml};
use crate::repo_guards::ts_tok::{
    JsTok, TokKind, eval_static_str, for_each_js_import_spec, is_ident_tok, is_plain_template,
    matching_close, matching_open, split_top_level, strip_outer_parens, tokenize_js,
};
use crate::repo_guards::{
    RepoGuardRule as R, RepoGuardRules, read_source_lossy, walk_dir_skipping,
};
use crate::text::is_word_start;

pub const BANNED_WEB_WALL_PACKAGES: &[&str] = &[
    "puppeteer-extra-plugin-stealth",
    "playwright-extra-plugin-stealth",
    "playwright-stealth",
    "puppeteer-stealth",
    "undetected-chromedriver",
    "rebrowser-puppeteer",
    "rebrowser-playwright",
    "2captcha",
    "@2captcha/captcha-solver",
    "anticaptcha",
    "@antiadmin/anticaptchaofficial",
    "capsolver",
    "capsolver-npm",
    "node-capsolver",
    "capmonster",
    "nopecha",
    "deathbycaptcha",
    "puppeteer-extra-plugin-recaptcha",
    "solver-captcha",
    "fingerprint-injector",
    "fingerprint-generator",
];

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

pub fn is_banned_web_package(spec: &str) -> bool {
    let lower = spec.trim().to_ascii_lowercase();
    BANNED_WEB_WALL_PACKAGES
        .iter()
        .any(|&p| lower == p || lower.starts_with(&format!("{p}/")))
}

fn banned_web_in_ver(val: &str) -> Option<&'static str> {
    let l = val.trim().to_ascii_lowercase();
    BANNED_WEB_WALL_PACKAGES.iter().copied().find(|&p| {
        l.starts_with(&format!("npm:{p}@"))
            || l == format!("npm:{p}")
            || l.contains(&format!("/{p}.git"))
            || l.contains(&format!("/{p}#"))
            || l.ends_with(&format!("/{p}"))
    })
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
        "captcha|stealth|undetected|fingerprint|chaser|spider|nodriver|patchright|camoufox|cloakbrowser|capsolver|capmonster|nopecha|turnstile|ja3|impersonate|automationcontrolled|enable-automation|navigator|webdriver|webgl|canvas|audiobuffer|analysernode|permissions|chrome|defineproperty|defineproperties|unmasked_vendor|unmasked_renderer|concat|\\x|\\u{",
    )
}

pub fn scan_rust_source_for_bot_walls(source: &str, rel: &str, out: &mut Vec<Violation>) {
    if rel == SELF_RUST_FILE || !rust_needs_bot_wall_lex(source) {
        return;
    }
    let lex = lex_source(Language::Rust, source);
    let mut seen = BTreeSet::new();
    for view in &lex.line_views {
        if !lex.is_line_in_test(view.line_no)
            && let Some(c) = rust_banned_import(&view.code_no_strings)
            && seen.insert((view.line_no, "crate-import"))
        {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint Rust import {c:?}");
            push_v(out, R::BotWallsRustCdpInjection, rel, view.line_no, msg);
        }
    }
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

fn rust_banned_import(line: &str) -> Option<&str> {
    let mut rest = line.trim_start();
    if let Some(after_pub) = rest.strip_prefix("pub") {
        let trimmed = after_pub.trim_start();
        if trimmed.starts_with('(')
            && let Some(close) = trimmed.find(')')
        {
            rest = trimmed[close + 1..].trim_start();
        } else if after_pub.starts_with(char::is_whitespace) {
            rest = trimmed;
        }
    }
    let tail = rest
        .strip_prefix("use ")
        .map(|s| {
            s.trim_start()
                .strip_prefix("::")
                .unwrap_or(s.trim_start())
                .trim_start()
        })
        .or_else(|| {
            rest.strip_prefix("extern")
                .map(str::trim_start)
                .and_then(|s| s.strip_prefix("crate"))
                .filter(|s| s.starts_with(char::is_whitespace))
                .map(str::trim_start)
        })?;
    let items: Box<dyn Iterator<Item = &str>> = if let Some(inner) = tail.strip_prefix('{') {
        Box::new(inner.split(','))
    } else {
        Box::new(std::iter::once(tail))
    };
    for raw in items {
        let seg = raw.trim().strip_prefix("::").unwrap_or(raw.trim());
        let end = seg
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if end > 0 && is_banned_cargo_crate(&seg[..end]) {
            return Some(&seg[..end]);
        }
    }
    None
}

fn decode_rust_str(raw: &str, value: &str) -> String {
    if has_tok(raw, "r\"|r#|br\"|br#|cr\"|cr#") && raw.starts_with(['r', 'b', 'c']) {
        return value.to_string();
    }
    let (mut out, mut chars) = (String::with_capacity(value.len()), value.chars().peekable());
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else { break };
        match esc {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' | '"' | '\'' => out.push(esc),
            'x' => {
                let h: String = chars.by_ref().take(2).collect();
                if h.len() == 2
                    && let Ok(v) = u8::from_str_radix(&h, 16)
                {
                    out.push(v as char);
                }
            }
            'u' if chars.peek() == Some(&'{') => {
                chars.next();
                let hex: String = chars.by_ref().take_while(|&c| c != '}').take(6).collect();
                if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                }
            }
            o => {
                out.push('\\');
                out.push(o);
            }
        }
    }
    out
}

fn collect_rust_concats(lex: &LexedFile) -> Vec<(usize, String)> {
    let (code, bytes, mut out, mut pos) = (
        &lex.code_no_strings,
        lex.code_no_strings.as_bytes(),
        Vec::new(),
        0usize,
    );
    while let Some(rel) = code[pos..].find("concat!") {
        let start = pos + rel;
        pos = start + 7;
        if !is_word_start(bytes, start) {
            continue;
        }
        let mut cur = pos;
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

pub fn scan_package_json_for_bot_walls(json_text: &str, rel: &str, out: &mut Vec<Violation>) {
    let parsed = match parse_json(json_text) {
        Ok(v) => v,
        Err(err) => {
            push_v(
                out,
                R::BotWallsWebDeps,
                rel,
                1,
                format!("failed to parse package.json: {err}"),
            );
            return;
        }
    };
    for sec in
        "dependencies|devDependencies|peerDependencies|optionalDependencies|bundledDependencies|bundleDependencies|overrides|resolutions".split('|')
    {
        if let Some(v) = parsed.get(sec) {
            scan_dep_json(v, sec, rel, out);
        }
    }
    if let Some(ov) = parsed.get("pnpm").and_then(|p| p.get("overrides")) {
        scan_dep_json(ov, "pnpm.overrides", rel, out);
    }
}

fn scan_dep_json(val: &JsonVal, sec: &str, rel: &str, out: &mut Vec<Violation>) {
    match val {
        JsonVal::Arr(items) => {
            for item in items {
                if let JsonVal::Str(p) = item
                    && is_banned_web_package(p)
                {
                    let msg = format!("forbidden stealth/CAPTCHA/fingerprint dep {p:?} in {sec}");
                    push_v(out, R::BotWallsWebDeps, rel, 1, msg);
                }
            }
        }
        JsonVal::Obj(entries) => {
            for (pkg, ver) in entries {
                if is_banned_web_package(pkg) {
                    let msg = format!("forbidden stealth/CAPTCHA/fingerprint dep {pkg:?} in {sec}");
                    push_v(out, R::BotWallsWebDeps, rel, 1, msg);
                }
                if let JsonVal::Str(v) = ver
                    && banned_web_in_ver(v).is_some()
                {
                    let msg = format!(
                        "forbidden aliased stealth/CAPTCHA/fingerprint dep {pkg:?} -> {v:?} in {sec}"
                    );
                    push_v(out, R::BotWallsWebDeps, rel, 1, msg);
                }
                if matches!(ver, JsonVal::Obj(_) | JsonVal::Arr(_)) {
                    scan_dep_json(ver, &format!("{sec}.{pkg}"), rel, out);
                }
            }
        }
        _ => {}
    }
}

pub fn scan_web_lockfile_for_bot_walls(lock_text: &str, rel: &str, out: &mut Vec<Violation>) {
    if rel.ends_with("package-lock.json") {
        let parsed = match parse_json(lock_text) {
            Ok(v) => v,
            Err(err) => {
                let msg = format!("failed to parse package-lock.json: {err}");
                push_v(out, R::BotWallsWebDeps, rel, 1, msg);
                return;
            }
        };
        if let Some(JsonVal::Obj(pkgs)) = parsed.get("packages") {
            for (k, _) in pkgs {
                if let Some((_, name)) = k.rsplit_once("node_modules/")
                    && is_banned_web_package(name)
                {
                    let msg = format!(
                        "forbidden stealth/CAPTCHA/fingerprint package {name:?} in lockfile"
                    );
                    push_v(out, R::BotWallsWebDeps, rel, 1, msg);
                }
            }
        }
        if let Some(deps) = parsed.get("dependencies") {
            scan_dep_json(deps, "dependencies", rel, out);
        }
        return;
    }
    let valid_tok = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'@' | b'/' | b'_' | b'.' | b'-'))
    };
    for (idx, raw) in lock_text.lines().enumerate() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let u = t.trim_start_matches(['\'', '"', '/']);
        if let Some((head, _)) = u.split_once('@') {
            let pkg = if u.starts_with('@') {
                u.get(1..)
                    .and_then(|r| r.split_once('@'))
                    .map(|(s, _)| &u[..s.len() + 1])
                    .unwrap_or("")
            } else {
                head
            };
            if valid_tok(pkg) && is_banned_web_package(pkg) {
                let msg = format!(
                    "forbidden transitive stealth/CAPTCHA/fingerprint package {:?} in lockfile",
                    pkg.to_ascii_lowercase()
                );
                push_v(out, R::BotWallsWebDeps, rel, idx + 1, msg);
                continue;
            }
        }
        if let Some(rest) = t.strip_prefix("version:") {
            let v = rest.trim().trim_matches(['\'', '"']);
            if let Some(pkg) = banned_web_in_ver(v) {
                let msg = format!(
                    "forbidden aliased stealth/CAPTCHA/fingerprint package {pkg:?} in lockfile"
                );
                push_v(out, R::BotWallsWebDeps, rel, idx + 1, msg);
            }
        } else if let Some(k) = t
            .strip_suffix(':')
            .map(|s| s.trim().trim_matches(['\'', '"']))
            && valid_tok(k)
            && is_banned_web_package(k)
        {
            let msg = format!("forbidden stealth/CAPTCHA/fingerprint package {k:?} in lockfile");
            push_v(out, R::BotWallsWebDeps, rel, idx + 1, msg);
        }
    }
}

fn scan_extra_js_requires(toks: &[JsTok], src: &str, mut cb: impl FnMut(usize, &str)) {
    for i in 0..toks.len() {
        if is_ident_tok(Some(&toks[i]), "require")
            && matches!(
                toks.get(i + 1).map(|t| &t.kind),
                Some(TokKind::Punct(b'.') | TokKind::OptChain)
            )
            && is_ident_tok(toks.get(i + 2), "resolve")
            && toks
                .get(i + 3)
                .is_some_and(|t| t.kind == TokKind::Punct(b'('))
            && let Some(c) = matching_close(toks, i + 3)
            && let Some(s) = eval_static_str(&toks[i + 4..c], src)
        {
            cb(toks[i].offset, &s);
        } else if is_ident_tok(Some(&toks[i]), "createRequire")
            && toks
                .get(i + 1)
                .is_some_and(|t| t.kind == TokKind::Punct(b'('))
            && let Some(c1) = matching_close(toks, i + 1)
            && toks
                .get(c1 + 1)
                .is_some_and(|t| t.kind == TokKind::Punct(b'('))
            && let Some(c2) = matching_close(toks, c1 + 1)
            && let Some(s) = eval_static_str(&toks[c1 + 2..c2], src)
        {
            cb(toks[i].offset, &s);
        }
    }
}

fn js_needs_bot_wall_lex(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    has_tok(
        &lower,
        "stealth|undetected|rebrowser|captcha|capsolver|capmonster|nopecha|fingerprint|navigator|webdriver|automationcontrolled|enable-automation|excludeswitches|ignoredefaultargs|window|webgl|canvas|audiobuffer|analysernode|permissions|screen|unmasked_vendor|unmasked_renderer",
    ) || (lower.contains('+') && (lower.contains("require") || lower.contains("import")))
}

pub fn scan_js_source_for_bot_walls(
    source: &str,
    rel: &str,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) {
    let Some(lang @ Language::TsJs { .. }) = Language::from_path(rel) else {
        return;
    };
    if !js_needs_bot_wall_lex(source) {
        return;
    }
    let lex = lex_source(lang, source);
    let toks = tokenize_js(&lex);
    if rules.is_enabled(R::BotWallsWebDeps) {
        let mut check_imp = |off: usize, spec: &str| {
            if is_banned_web_package(spec) {
                let msg = format!("forbidden stealth/CAPTCHA/fingerprint import {spec:?}");
                push_v(out, R::BotWallsWebDeps, rel, lex.line_of_offset(off), msg);
            }
        };
        for_each_js_import_spec(&toks, &lex.normalized_source, &mut check_imp);
        scan_extra_js_requires(&toks, &lex.normalized_source, &mut check_imp);
    }
    if rules.is_enabled(R::BotWallsWebStealthScript) {
        for (off, reason) in scan_js_stealth(&toks, &lex.normalized_source, false) {
            let msg = format!("forbidden browser stealth/fingerprint override ({reason})");
            push_v(
                out,
                R::BotWallsWebStealthScript,
                rel,
                lex.line_of_offset(off),
                msg,
            );
        }
        scan_js_exclude_switches(rel, &lex, &toks, out);
        scan_js_string_tokens(rel, &lex, &toks, out);
    }
}

fn scan_js_string_tokens(rel: &str, lex: &LexedFile, toks: &[JsTok], out: &mut Vec<Violation>) {
    let src = &lex.normalized_source;
    let mut i = 0usize;
    while i < toks.len() {
        let mut text_opt: Option<String> = None;
        let start_off = toks[i].offset;
        if matches!(&toks[i].kind, TokKind::Template(_)) && !is_plain_template(&toks[i], src) {
            let (mut joined, mut j, mut d) = (String::new(), i, 0usize);
            while j < toks.len() {
                match &toks[j].kind {
                    TokKind::Template(s) if d == 0 => {
                        joined.push_str(s);
                        if src.as_bytes().get(toks[j].end.saturating_sub(1)) == Some(&b'`') {
                            j += 1;
                            break;
                        }
                    }
                    TokKind::Punct(b'{') => d += 1,
                    TokKind::Punct(b'}') => d = d.saturating_sub(1),
                    _ => {}
                }
                j += 1;
            }
            text_opt = Some(joined);
            i = j;
        } else if matches!(&toks[i].kind, TokKind::Str(_) | TokKind::Template(_))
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
            text_opt = eval_static_str(&toks[i..end], src);
            i = end;
        } else {
            if let TokKind::Str(s) | TokKind::Template(s) = &toks[i].kind {
                text_opt = Some(s.clone());
            }
            i += 1;
        }
        if let Some(text) = text_opt {
            let line = lex.line_of_offset(start_off);
            if text.contains("AutomationControlled") {
                let msg = "forbidden Chromium AutomationControlled stealth switch";
                push_v(out, R::BotWallsWebStealthScript, rel, line, msg);
            }
            if let Some(reason) = detect_embedded_js_stealth(&text) {
                let msg = format!("forbidden injected stealth/fingerprint script ({reason})");
                push_v(out, R::BotWallsWebStealthScript, rel, line, msg);
            }
        }
    }
}

fn scan_js_exclude_switches(rel: &str, lex: &LexedFile, toks: &[JsTok], out: &mut Vec<Violation>) {
    for i in 0..toks.len() {
        let is_key = matches!(&toks[i].kind, TokKind::Ident(s) | TokKind::Str(s) if s == "excludeSwitches" || s == "ignoreDefaultArgs");
        if !is_key || toks.get(i + 1).map(|t| &t.kind) != Some(&TokKind::Punct(b':')) {
            continue;
        }
        let (mut j, mut depth) = (i + 2, 0usize);
        while j < toks.len() {
            match &toks[j].kind {
                TokKind::Punct(b'[' | b'{' | b'(') => depth += 1,
                TokKind::Punct(b']' | b'}' | b')') if depth == 0 => break,
                TokKind::Punct(b']' | b'}' | b')') => depth -= 1,
                TokKind::Punct(b',' | b';') if depth == 0 => break,
                TokKind::Str(s) | TokKind::Template(s) if s.contains("enable-automation") => {
                    let msg = "forbidden Chromium enable-automation stealth switch suppression";
                    push_v(
                        out,
                        R::BotWallsWebStealthScript,
                        rel,
                        lex.line_of_offset(toks[i].offset),
                        msg,
                    );
                    break;
                }
                _ => {}
            }
            j += 1;
        }
    }
}

fn detect_embedded_js_stealth(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    if !has_tok(
        &lower,
        "navigator|webdriver|webgl|canvas|audiobuffer|analysernode|permissions|chrome|defineproperty|defineproperties|unmasked_vendor|unmasked_renderer",
    ) {
        return None;
    }
    let lex = lex_source(Language::TsJs { is_jsx: false }, text);
    scan_js_stealth(&tokenize_js(&lex), &lex.normalized_source, true)
        .into_iter()
        .next()
        .map(|(_, r)| r)
}

fn expr_end(toks: &[JsTok], start: usize, stop_at_colon: bool) -> usize {
    let (mut end, mut depth) = (start, 0usize);
    while end < toks.len() {
        match toks[end].kind {
            TokKind::Punct(b'(' | b'{' | b'[') => depth += 1,
            TokKind::Punct(b')' | b'}' | b']') if depth == 0 => break,
            TokKind::Punct(b')' | b'}' | b']') => depth -= 1,
            TokKind::Punct(b';' | b',') if depth == 0 => break,
            TokKind::Punct(b'=' | b'?' | b':') if stop_at_colon && depth == 0 => break,
            _ => {}
        }
        end += 1;
    }
    end
}

fn scan_js_stealth(toks: &[JsTok], src: &str, embedded: bool) -> Vec<(usize, &'static str)> {
    let mut aliases: BTreeSet<String> = BTreeSet::from(["navigator".to_string()]);
    for i in 0..toks.len() {
        if matches!(&toks[i].kind, TokKind::Ident(k) if matches!(k.as_str(), "const" | "let" | "var"))
            && let Some(TokKind::Ident(name)) = toks.get(i + 1).map(|t| &t.kind)
            && toks.get(i + 2).map(|t| &t.kind) == Some(&TokKind::Punct(b'='))
        {
            let end = expr_end(toks, i + 3, false);
            if is_nav_target(&toks[i + 3..end], &aliases, src) {
                aliases.insert(name.clone());
            }
        }
    }
    let mut hits = Vec::new();
    for i in 0..toks.len() {
        if toks[i].kind == TokKind::Punct(b'(')
            && let Some(close) = matching_close(toks, i)
            && let Some((cs, obj, prop)) = extract_obj_prop_before(toks, i, src)
        {
            let args = split_top_level(&toks[i + 1..close], b',');
            if (obj == "Object" || obj == "Reflect") && prop == "defineProperty" && args.len() >= 2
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
            } else if prop == "__defineGetter__"
                && i >= 2
                && let Some(rs) = member_start(toks, i - 1)
                && is_nav_target(&toks[rs..i - 2], &aliases, src)
            {
                hits.push((toks[rs].offset, "navigator __defineGetter__ override"));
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
            let end = expr_end(toks, i + 1, true);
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
    let (inner, mut depth) = (&s[1..close], 0usize);
    for (i, tok) in inner.iter().enumerate() {
        match tok.kind {
            TokKind::Punct(b'{' | b'[' | b'(') => depth += 1,
            TokKind::Punct(b'}' | b']' | b')') => depth = depth.saturating_sub(1),
            TokKind::Punct(b':') if depth == 0 && i > 0 => {
                if matches!(&inner[i - 1].kind, TokKind::Ident(k) | TokKind::Str(k) if k == target)
                {
                    return true;
                }
                if inner[i - 1].kind == TokKind::Punct(b']')
                    && let Some(bo) = matching_open(inner, i - 1)
                    && eval_static_str(&inner[bo + 1..i - 1], src).as_deref() == Some(target)
                {
                    return true;
                }
            }
            _ => {}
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
        "package.json" if rules.is_enabled(R::BotWallsWebDeps) => {
            if !check_skip_dirs || !has_skipped_dir(rel, SRC_SKIP_DIRS) {
                scan_package_json_for_bot_walls(content, rel, out);
            }
        }
        "pnpm-lock.yaml" | "package-lock.json" | "yarn.lock"
            if rules.is_enabled(R::BotWallsWebDeps) =>
        {
            if !check_skip_dirs || !has_skipped_dir(rel, SRC_SKIP_DIRS) {
                scan_web_lockfile_for_bot_walls(content, rel, out);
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
        _ if matches!(Language::from_path(rel), Some(Language::TsJs { .. }))
            && (rules.is_enabled(R::BotWallsWebDeps)
                || rules.is_enabled(R::BotWallsWebStealthScript))
            && (!check_skip_dirs || !has_skipped_dir(rel, SRC_SKIP_DIRS)) =>
        {
            scan_js_source_for_bot_walls(content, rel, rules, out);
        }
        _ => {}
    }
}

fn walk_matching_sub(
    repo_root: &Path,
    sub: &str,
    skip_dirs: &[&str],
    staged_only: bool,
    staged: &BTreeSet<String>,
    rules: &RepoGuardRules,
    out: &mut Vec<Violation>,
) -> Result<(), String> {
    let dir = repo_root.join(sub);
    if !dir.is_dir() {
        return Ok(());
    }
    let mut found = Vec::new();
    walk_dir_skipping(&dir, repo_root, skip_dirs, &mut found)?;
    for (full, rel) in found {
        if (!staged_only || staged.contains(&rel))
            && let Some(s) = read_source_lossy(&full)?
        {
            scan_file_with_rules(&rel, &s, rules, false, out);
        }
    }
    Ok(())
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
            walk_matching_sub(
                repo_root,
                sub,
                MANIFEST_SKIP_DIRS,
                staged_only,
                staged,
                rules,
                out,
            )?;
        }
    }
    if rules.is_enabled(R::BotWallsWebDeps) || rules.is_enabled(R::BotWallsWebStealthScript) {
        for sub in ["app", "extensions"] {
            walk_matching_sub(
                repo_root,
                sub,
                SRC_SKIP_DIRS,
                staged_only,
                staged,
                rules,
                out,
            )?;
        }
    }
    Ok(())
}

enum JsonVal {
    Prim,
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

impl JsonVal {
    fn get(&self, key: &str) -> Option<&JsonVal> {
        match self {
            JsonVal::Obj(es) => es.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    b: &'a [u8],
    i: usize,
}

fn parse_json(input: &str) -> Result<JsonVal, String> {
    let mut p = JsonParser {
        b: input.as_bytes(),
        i: 0,
    };
    let v = p.val()?;
    p.ws();
    (p.i == p.b.len())
        .then_some(v)
        .ok_or_else(|| format!("trailing bytes at {}", p.i))
}

impl<'a> JsonParser<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\r' | b'\n') {
            self.i += 1;
        }
    }

    fn val(&mut self) -> Result<JsonVal, String> {
        self.ws();
        match *self.b.get(self.i).ok_or("unexpected EOF")? {
            b'"' => self.str().map(JsonVal::Str),
            b'{' => self
                .seq(b'}', |p| {
                    p.ws();
                    let k = p.str()?;
                    p.ws();
                    if p.b.get(p.i) != Some(&b':') {
                        return Err("expected ':'".to_string());
                    }
                    p.i += 1;
                    Ok((k, p.val()?))
                })
                .map(JsonVal::Obj),
            b'[' => self.seq(b']', Self::val).map(JsonVal::Arr),
            b't' => self.lit(b"true"),
            b'f' => self.lit(b"false"),
            b'n' => self.lit(b"null"),
            b'-' | b'0'..=b'9' => self.num(),
            _ => Err(format!("unexpected byte at {}", self.i)),
        }
    }

    fn lit(&mut self, kw: &[u8]) -> Result<JsonVal, String> {
        if self.b[self.i..].starts_with(kw) {
            self.i += kw.len();
            Ok(JsonVal::Prim)
        } else {
            Err(format!("invalid literal at {}", self.i))
        }
    }

    fn digits(&mut self) -> bool {
        let s = self.i;
        while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
            self.i += 1;
        }
        self.i > s
    }

    fn num(&mut self) -> Result<JsonVal, String> {
        if self.b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        if !self.digits() {
            return Err("invalid number".to_string());
        }
        if self.b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !self.digits() {
                return Err("invalid fraction".to_string());
            }
        }
        if matches!(self.b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.digits() {
                return Err("invalid exponent".to_string());
            }
        }
        Ok(JsonVal::Prim)
    }

    fn str(&mut self) -> Result<String, String> {
        if self.b.get(self.i) != Some(&b'"') {
            return Err("expected string".to_string());
        }
        self.i += 1;
        let mut out = String::new();
        while self.i < self.b.len() {
            let byte = self.b[self.i];
            if byte == b'"' {
                self.i += 1;
                return Ok(out);
            }
            if byte == b'\\' {
                self.i += 1;
                let esc = *self.b.get(self.i).ok_or("unterminated escape")?;
                self.i += 1;
                match esc {
                    b'"' | b'\\' | b'/' => out.push(esc as char),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let h =
                            std::str::from_utf8(self.b.get(self.i..self.i + 4).ok_or("short \\u")?)
                                .map_err(|_| "bad \\u")?;
                        self.i += 4;
                        if let Some(c) =
                            char::from_u32(u32::from_str_radix(h, 16).map_err(|_| "bad \\u")?)
                        {
                            out.push(c);
                        }
                    }
                    _ => return Err("invalid escape".to_string()),
                }
                continue;
            }
            if byte < 0x20 {
                return Err("unescaped control char".to_string());
            }
            let ch = std::str::from_utf8(&self.b[self.i..])
                .map_err(|_| "invalid UTF-8")?
                .chars()
                .next()
                .ok_or("EOF")?;
            out.push(ch);
            self.i += ch.len_utf8();
        }
        Err("unterminated string".to_string())
    }

    fn seq<T>(
        &mut self,
        close: u8,
        mut item: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        self.i += 1;
        self.ws();
        let mut out = Vec::new();
        if self.b.get(self.i) == Some(&close) {
            self.i += 1;
            return Ok(out);
        }
        loop {
            out.push(item(self)?);
            self.ws();
            match self.b.get(self.i) {
                Some(b',') => self.i += 1,
                Some(&c) if c == close => {
                    self.i += 1;
                    return Ok(out);
                }
                _ => return Err("expected ',' or closing delimiter".to_string()),
            }
        }
    }
}
