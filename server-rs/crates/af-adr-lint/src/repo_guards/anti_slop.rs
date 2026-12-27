use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use crate::Violation;
use crate::lexer::{CommentKind, Language, LexedFile, lex_source};
use crate::repo_guards::ts_tok::{JsTok, TokKind, is_ident_tok, matching_close, tokenize_js};
use crate::repo_guards::{RepoGuardRule as R, RepoGuardRules};
use crate::rules::{contains_brand_term, contains_word};
use crate::text::{AsciiNeedleSet, contains_ascii_icase, is_word_end, is_word_start};

fn inspiration_needle_set() -> &'static AsciiNeedleSet {
    static SET: OnceLock<AsciiNeedleSet> = OnceLock::new();
    SET.get_or_init(|| AsciiNeedleSet::new(INSPIRATION_NAMES.iter().map(|s| s.as_bytes().to_vec())))
}

const INSPIRATION_NAMES: &[&str] = &[
    "orca", "rakazo", "hermes", "openclaw", "nanoclaw", "goose", "paseo",
];

const PRIMARY_UI_SINGLE_TOKENS: &[&str] = &[
    "L0",
    "L1",
    "L2",
    "L3",
    "Arbiter",
    "InputArbiter",
    "native_recipe_v2",
    "Inert",
];

fn push_v(out: &mut Vec<Violation>, rule: R, path: &str, line: usize, msg: String) {
    out.push(Violation {
        rule: rule.as_str(),
        path: path.to_string(),
        line,
        message: msg,
    });
}

pub fn scan_anti_slop_source(
    rel_path: &str,
    source: &str,
    strict: bool,
    rules: &RepoGuardRules,
    violations: &mut Vec<Violation>,
) {
    let is_test = is_anti_slop_test_or_fixture(rel_path);
    let lang = Language::from_path(rel_path);
    let src_bytes = source.as_bytes();

    let need_ext = !is_test
        && rules.is_enabled(R::NoStaticExtensionImport)
        && (rel_path.starts_with("app/")
            || rel_path.starts_with("crates/")
            || rel_path.starts_with("server-rs/"))
        && !rel_path.starts_with("extensions/");
    let ext_hit = match lang {
        Some(Language::Rust) => need_ext && source.contains("ext_mcp_"),
        Some(Language::TsJs { .. }) => {
            need_ext && (contains_ascii_icase(src_bytes, b"ext-mcp-") || source.contains('\\'))
        }
        _ => false,
    };

    let is_hot = rel_path.ends_with(".hot.ts") || rel_path.ends_with(".hot.tsx");
    let need_hot = is_hot
        && matches!(lang, Some(Language::TsJs { .. }))
        && (rules.is_enabled(R::HotPathNoTimers)
            || (!is_test && rules.is_enabled(R::HotPathNoPerTickAllocOrSort)));

    let in_p5 = is_p5_scoped_path(rel_path) || strict;
    let is_ui_inspiration_target = rel_path.starts_with("experiments/desk-gpui/")
        || (rel_path.starts_with("mobile/")
            && !rel_path.ends_with(".gradle.kts")
            && !rel_path.ends_with(".gradle"));
    let need_insp = !is_test
        && rules.is_enabled(R::NoInspirationNames)
        && ((in_p5 && (rel_path.starts_with("app/") || rel_path.starts_with("extensions/")))
            || is_ui_inspiration_target)
        && !is_importer_source_allowlist(rel_path);
    let insp_hit = need_insp && inspiration_needle_set().matches(src_bytes);

    let need_p5_comments = !is_test && in_p5 && rules.is_enabled(R::P5NoSlopCommentsOrEmptyCatch);
    let need_p5_toks = !is_test
        && in_p5
        && matches!(lang, Some(Language::TsJs { .. }))
        && (rules.is_enabled(R::NoSilentCatch) || rules.is_enabled(R::NoStubOkTrue));

    let lexed = if ext_hit || need_hot || insp_hit || need_p5_comments || need_p5_toks {
        lang.map(|l| lex_source(l, source))
    } else {
        None
    };
    let toks = if ext_hit || need_hot || need_p5_toks {
        lexed
            .as_ref()
            .and_then(|lex| matches!(lex.language, Language::TsJs { .. }).then(|| tokenize_js(lex)))
    } else {
        None
    };

    if ext_hit && let Some(lex) = lexed.as_ref() {
        match lex.language {
            Language::Rust => check_rust_static_extension_mod(rel_path, lex, violations),
            Language::TsJs { .. } => {
                if let Some(t) = toks.as_deref() {
                    check_ts_static_extension_import(rel_path, lex, t, violations);
                }
            }
            _ => {}
        }
    }

    if need_hot && let (Some(lex), Some(t)) = (lexed.as_ref(), toks.as_deref()) {
        if rules.is_enabled(R::HotPathNoTimers) {
            check_hot_timers(rel_path, lex, t, violations);
        }
        if !is_test && rules.is_enabled(R::HotPathNoPerTickAllocOrSort) {
            check_hot_alloc_or_sort(rel_path, lex, t, violations);
        }
    }

    if insp_hit {
        for (idx, line) in source.lines().enumerate() {
            if lexed
                .as_ref()
                .is_some_and(|lex| lex.is_line_in_test(idx + 1))
            {
                continue;
            }
            let lower = line.to_ascii_lowercase();
            for &name in INSPIRATION_NAMES {
                if contains_brand_term(&lower, name, false) {
                    let msg = format!("forbidden inspiration reference name {name:?}");
                    push_v(violations, R::NoInspirationNames, rel_path, idx + 1, msg);
                }
            }
        }
    }

    if !is_test
        && rules.is_enabled(R::NoPrimaryUiForbiddenTokens)
        && is_p5_primary_ui_path(rel_path)
    {
        let visible = strip_diagnostics_drawer_blocks(source);
        for (line_no, tok) in find_primary_ui_forbidden_tokens(&visible) {
            let msg = format!("forbidden primary UI internal token {tok:?}");
            push_v(
                violations,
                R::NoPrimaryUiForbiddenTokens,
                rel_path,
                line_no,
                msg,
            );
        }
    }

    if (need_p5_comments || need_p5_toks)
        && let Some(lex) = lexed.as_ref()
    {
        if need_p5_comments {
            check_slop_comments_and_suppressions(rel_path, lex, violations);
        }
        if let Some(t) = toks.as_deref() {
            if rules.is_enabled(R::NoSilentCatch) {
                check_silent_catches(rel_path, lex, t, violations);
            }
            if rules.is_enabled(R::NoStubOkTrue) {
                check_stub_ok_true(rel_path, lex, t, violations);
            }
        }
    }
}

fn check_rust_static_extension_mod(
    rel_path: &str,
    lex: &LexedFile,
    violations: &mut Vec<Violation>,
) {
    let (code, bytes) = (&lex.code_no_strings, lex.code_no_strings.as_bytes());
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        if &bytes[i..i + 3] == b"mod" && is_word_start(bytes, i) && is_word_end(bytes, i + 3) {
            let j = i
                + 3
                + code[i + 3..]
                    .bytes()
                    .take_while(u8::is_ascii_whitespace)
                    .count();
            if let Some(after) = code[j..].strip_prefix("ext_mcp_") {
                let tail_len = after
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                if tail_len > 0 {
                    let msg = format!(
                        "forbidden static extension module {}",
                        &code[j..j + 8 + tail_len]
                    );
                    push_v(
                        violations,
                        R::NoStaticExtensionImport,
                        rel_path,
                        lex.line_of_offset(i),
                        msg,
                    );
                }
            }
        }
        i += 1;
    }
}

fn check_ts_static_extension_import(
    rel_path: &str,
    lex: &LexedFile,
    toks: &[JsTok],
    violations: &mut Vec<Violation>,
) {
    let mut check_spec = |offset: usize, spec: &str| {
        if is_forbidden_ext_specifier(spec) {
            let msg = format!("forbidden static extension import {spec:?}");
            push_v(
                violations,
                R::NoStaticExtensionImport,
                rel_path,
                lex.line_of_offset(offset),
                msg,
            );
        }
    };

    let mut i = 0usize;
    while i < toks.len() {
        let prev_dot =
            i > 0 && matches!(toks[i - 1].kind, TokKind::Punct(b'.') | TokKind::OptChain);
        let next_kind = toks.get(i + 1).map(|t| &t.kind);
        if prev_dot || matches!(next_kind, Some(TokKind::Punct(b'.' | b':'))) {
            i += 1;
            continue;
        }
        let is_imp = is_ident_tok(Some(&toks[i]), "import");
        let is_exp = is_ident_tok(Some(&toks[i]), "export");
        if (is_imp || is_ident_tok(Some(&toks[i]), "require"))
            && next_kind == Some(&TokKind::Punct(b'('))
            && let Some(TokKind::Str(spec)) = toks.get(i + 2).map(|t| &t.kind)
        {
            check_spec(toks[i].offset, spec);
            i += 3;
            continue;
        }
        if is_imp && next_kind == Some(&TokKind::Punct(b'(')) {
            i += 2;
            continue;
        }
        if is_imp && let Some(TokKind::Str(spec)) = next_kind {
            check_spec(toks[i].offset, spec);
            i += 2;
            continue;
        }
        let is_reexport = is_exp
            && (matches!(next_kind, Some(TokKind::Punct(b'*' | b'{')))
                || (is_ident_tok(toks.get(i + 1), "type")
                    && matches!(
                        toks.get(i + 2).map(|t| &t.kind),
                        Some(TokKind::Punct(b'*' | b'{'))
                    )));
        if is_imp || is_reexport {
            let (mut j, mut depth) = (i + 1, 0usize);
            while j < toks.len() {
                match &toks[j].kind {
                    TokKind::Punct(b'{') => depth += 1,
                    TokKind::Punct(b'}') => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 && !is_ident_tok(toks.get(j + 1), "from") {
                            j += 1;
                            break;
                        }
                    }
                    TokKind::Punct(b';' | b'=' | b'(') if depth == 0 => break,
                    TokKind::Ident(s)
                        if depth == 0
                            && matches!(
                                s.as_str(),
                                "import"
                                    | "export"
                                    | "require"
                                    | "function"
                                    | "class"
                                    | "const"
                                    | "let"
                                    | "var"
                                    | "return"
                            ) =>
                    {
                        break;
                    }
                    TokKind::Ident(s) if depth == 0 && s == "from" => {
                        if let Some(TokKind::Str(spec)) = toks.get(j + 1).map(|t| &t.kind) {
                            check_spec(toks[i].offset, spec);
                        }
                        j += 1;
                        break;
                    }
                    _ => {}
                }
                j += 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
}

fn is_forbidden_ext_specifier(spec: &str) -> bool {
    let lower = spec.trim().replace('\\', "/").to_ascii_lowercase();
    let needle = "extensions/ext-mcp-";
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(needle) {
        let after = pos + rel + needle.len();
        if lower
            .as_bytes()
            .get(after)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return true;
        }
        pos = after;
    }
    ["ext-mcp-tasks", "ext-mcp-skills", "ext-mcp-files"]
        .iter()
        .any(|pkg| lower == *pkg || lower.starts_with(&format!("{pkg}/")))
}

pub fn find_unreferenced_internal_exports(
    strict_sources: &BTreeMap<String, String>,
    all_sources: &BTreeMap<String, String>,
    base_sources: &BTreeMap<String, String>,
    violations: &mut Vec<Violation>,
) {
    for (rel, source) in strict_sources {
        if is_anti_slop_test_or_fixture(rel) || is_entrypoint_or_barrel(rel) {
            continue;
        }
        let base_exports: BTreeSet<String> = base_sources
            .get(rel)
            .map(|src| {
                extract_internal_exports(src)
                    .into_iter()
                    .map(|(_, s)| s)
                    .collect()
            })
            .unwrap_or_default();
        for (line_no, symbol) in extract_internal_exports(source) {
            if !base_exports.contains(&symbol)
                && !all_sources
                    .iter()
                    .any(|(other, src)| other != rel && contains_word(src, &symbol))
            {
                let msg = format!("unreferenced internal export {symbol:?}");
                push_v(
                    violations,
                    R::NoUnreferencedInternalExport,
                    rel,
                    line_no,
                    msg,
                );
            }
        }
    }
}

fn check_hot_timers(
    rel_path: &str,
    lex: &LexedFile,
    toks: &[JsTok],
    violations: &mut Vec<Violation>,
) {
    for w in toks.windows(2) {
        if let TokKind::Ident(name) = &w[0].kind
            && matches!(name.as_str(), "setInterval" | "setTimeout" | "setImmediate")
            && w[1].kind == TokKind::Punct(b'(')
        {
            let msg = format!("timer call {name}() is forbidden in hot-path module");
            push_v(
                violations,
                R::HotPathNoTimers,
                rel_path,
                lex.line_of_offset(w[0].offset),
                msg,
            );
        }
    }
}

fn check_hot_alloc_or_sort(
    rel_path: &str,
    lex: &LexedFile,
    toks: &[JsTok],
    violations: &mut Vec<Violation>,
) {
    for w in toks.windows(3) {
        let is_new_coll = is_ident_tok(Some(&w[0]), "new")
            && matches!(&w[1].kind, TokKind::Ident(c) if c == "Set" || c == "Map")
            && w[2].kind == TokKind::Punct(b'(');
        let is_sort = matches!(w[0].kind, TokKind::Punct(b'.') | TokKind::OptChain)
            && matches!(&w[1].kind, TokKind::Ident(m) if m == "sort" || m == "toSorted")
            && w[2].kind == TokKind::Punct(b'(');
        if is_new_coll || is_sort {
            let msg =
                "per-tick Set/Map allocation or sort is forbidden in hot-path module".to_string();
            push_v(
                violations,
                R::HotPathNoPerTickAllocOrSort,
                rel_path,
                lex.line_of_offset(w[0].offset),
                msg,
            );
        }
    }
}

fn check_slop_comments_and_suppressions(
    rel_path: &str,
    lex: &LexedFile,
    violations: &mut Vec<Violation>,
) {
    for c in &lex.comments {
        let trimmed = c.content.trim_start();
        let is_line = matches!(c.kind, CommentKind::Line | CommentKind::DocLine);
        let is_banner = trimmed.starts_with("===")
            || trimmed.starts_with("---")
            || (is_line && trimmed.starts_with("***"));
        let is_todo = is_line
            && ["TODO", "FIXME", "HACK", "XXX"]
                .iter()
                .any(|kw| starts_with_word(trimmed, kw));
        let is_suppression = [
            "biome-ignore",
            "eslint-disable",
            "@ts-ignore",
            "@ts-expect-error",
        ]
        .iter()
        .any(|s| c.content.contains(s));
        if is_banner || is_todo || is_suppression {
            let msg = "banner, TODO/FIXME/HACK/XXX, or lint suppression is forbidden".to_string();
            push_v(
                violations,
                R::P5NoSlopCommentsOrEmptyCatch,
                rel_path,
                c.start_line,
                msg,
            );
        }
    }
    if matches!(lex.language, Language::Rust) {
        for view in &lex.line_views {
            if view.code_no_strings.contains("#[allow(")
                || view.code_no_strings.contains("#![allow(")
            {
                let msg = "#[allow(...)] lint suppression is forbidden".to_string();
                push_v(
                    violations,
                    R::P5NoSlopCommentsOrEmptyCatch,
                    rel_path,
                    view.line_no,
                    msg,
                );
            }
        }
    }
}

fn check_silent_catches(
    rel_path: &str,
    lex: &LexedFile,
    toks: &[JsTok],
    violations: &mut Vec<Violation>,
) {
    for i in 0..toks.len() {
        if !is_ident_tok(Some(&toks[i]), "catch") {
            continue;
        }
        let mut cur = i + 1;
        if toks.get(cur).map(|t| &t.kind) == Some(&TokKind::Punct(b'(')) {
            let Some(close_p) = matching_close(toks, cur) else {
                continue;
            };
            cur = close_p + 1;
        }
        let Some(close_b) = (toks.get(cur).map(|t| &t.kind) == Some(&TokKind::Punct(b'{')))
            .then(|| matching_close(toks, cur))
            .flatten()
        else {
            continue;
        };
        let mut body = &toks[cur + 1..close_b];
        if body.last().map(|t| &t.kind) == Some(&TokKind::Punct(b';')) {
            body = &body[..body.len() - 1];
        }
        let is_silent = body.is_empty()
            || matches!(body, [JsTok { kind: TokKind::Ident(k), .. }] if k == "undefined" || k == "null")
            || (body.len() == 2
                && is_ident_tok(Some(&body[0]), "void")
                && matches!(body[1].kind, TokKind::Ident(_) | TokKind::Num(_)));
        if is_silent {
            let msg = "silent or void-only catch block is forbidden".to_string();
            push_v(
                violations,
                R::NoSilentCatch,
                rel_path,
                lex.line_of_offset(toks[i].offset),
                msg,
            );
        }
    }
}

fn check_stub_ok_true(
    rel_path: &str,
    lex: &LexedFile,
    toks: &[JsTok],
    violations: &mut Vec<Violation>,
) {
    for i in 0..toks.len() {
        let is_return_stub = i + 6 < toks.len()
            && is_ident_tok(Some(&toks[i]), "return")
            && is_ok_true_obj(&toks[i + 1..i + 6])
            && toks[i + 6].kind == TokKind::Punct(b';');
        let is_arrow_stub = i + 7 < toks.len()
            && toks[i].kind == TokKind::Arrow
            && toks[i + 1].kind == TokKind::Punct(b'(')
            && is_ok_true_obj(&toks[i + 2..i + 7])
            && toks[i + 7].kind == TokKind::Punct(b')');
        if is_return_stub || is_arrow_stub {
            let msg = "stub `{ ok: true }` return is forbidden".to_string();
            push_v(
                violations,
                R::NoStubOkTrue,
                rel_path,
                lex.line_of_offset(toks[i].offset),
                msg,
            );
        }
    }
}

fn is_ok_true_obj(slice: &[JsTok]) -> bool {
    slice.len() == 5
        && slice[0].kind == TokKind::Punct(b'{')
        && is_ident_tok(Some(&slice[1]), "ok")
        && slice[2].kind == TokKind::Punct(b':')
        && is_ident_tok(Some(&slice[3]), "true")
        && slice[4].kind == TokKind::Punct(b'}')
}

fn strip_diagnostics_drawer_blocks(source: &str) -> String {
    let (mut out, mut cursor) = (source.as_bytes().to_vec(), 0usize);
    while let Some(rel) = source[cursor..].find("data-diagnostics-drawer") {
        let marker = cursor + rel;
        let Some(tag_open) = source[..marker].rfind('<') else {
            cursor = marker + 1;
            continue;
        };
        if source[tag_open..marker].contains('>') {
            cursor = marker + "data-diagnostics-drawer".len();
            continue;
        }
        let Some(gt_rel) = source[marker..].find('>') else {
            break;
        };
        let body_start = marker + gt_rel + 1;
        let Some(end) = ["</details>", "</section>", "</div>", "</aside>"]
            .iter()
            .filter_map(|c| {
                source[body_start..]
                    .find(c)
                    .map(|p| body_start + p + c.len())
            })
            .min()
        else {
            cursor = body_start;
            continue;
        };
        for b in &mut out[tag_open..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        cursor = end;
    }
    String::from_utf8(out).unwrap_or_else(|_| source.to_string())
}

fn find_primary_ui_forbidden_tokens(visible: &str) -> Vec<(usize, &'static str)> {
    let mut hits = Vec::new();
    for (idx, line) in visible.lines().enumerate() {
        if let Some(&tok) = PRIMARY_UI_SINGLE_TOKENS
            .iter()
            .find(|&&t| contains_word(line, t))
        {
            hits.push((idx + 1, tok));
        }
    }
    for (first, second, label) in [
        ("Class", "B", "Class B"),
        ("SOUL", "SHA-256", "SOUL SHA-256"),
    ] {
        for offset in find_two_word_phrase_offsets(visible, first, second) {
            let line_no = 1 + visible[..offset].bytes().filter(|&b| b == b'\n').count();
            hits.push((line_no, label));
        }
    }
    hits
}

fn find_two_word_phrase_offsets(haystack: &str, first: &str, second: &str) -> Vec<usize> {
    let (h, f, s) = (haystack.as_bytes(), first.as_bytes(), second.as_bytes());
    let mut out = Vec::new();
    for i in 0..h.len().saturating_sub(f.len()) {
        if &h[i..i + f.len()] != f || !is_word_start(h, i) || !is_word_end(h, i + f.len()) {
            continue;
        }
        let ws = h[i + f.len()..]
            .iter()
            .take_while(|b| b.is_ascii_whitespace())
            .count();
        let j = i + f.len() + ws;
        if ws > 0
            && j + s.len() <= h.len()
            && &h[j..j + s.len()] == s
            && is_word_end(h, j + s.len())
        {
            out.push(i);
        }
    }
    out
}

fn extract_internal_exports(source: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (idx, line) in source.lines().enumerate() {
        let Some(after_export) = strip_kw_ws(line.trim_start(), "export") else {
            continue;
        };
        let rest = strip_kw_ws(after_export, "async").unwrap_or(after_export);
        let Some(ident_src) = strip_kw_ws(rest, "function")
            .or_else(|| strip_kw_ws(rest, "const"))
            .or_else(|| strip_kw_ws(rest, "class"))
        else {
            continue;
        };
        let end = ident_src
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$')
            .count();
        if end > 0 {
            out.push((idx + 1, ident_src[..end].to_string()));
        }
    }
    out
}

fn strip_kw_ws<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    rest.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_whitespace())
        .then(|| rest.trim_start())
}

fn starts_with_word(s: &str, word: &str) -> bool {
    s.strip_prefix(word).is_some_and(|r| {
        r.bytes()
            .next()
            .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
    })
}

pub fn is_anti_slop_test_or_fixture(rel: &str) -> bool {
    rel.split('/').any(|s| {
        matches!(
            s,
            "test" | "tests" | "androidTest" | "e2e" | "fixtures" | "parity"
        )
    }) || (rel.starts_with("mobile/ios/") && rel.split('/').any(|s| s.ends_with("Tests")))
        || rel.ends_with("Test.kt")
        || rel.ends_with("Tests.kt")
        || rel.ends_with("Test.swift")
        || rel.ends_with("Tests.swift")
        || rel.ends_with("_test.rs")
        || rel.ends_with("_tests.rs")
        || rel.rsplit_once(".test.").is_some_and(|(_, ext)| {
            matches!(
                ext,
                "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs"
            )
        })
}

fn is_entrypoint_or_barrel(rel: &str) -> bool {
    if rel.starts_with("app/packages/contracts/")
        || rel.contains("/routes/")
        || rel.ends_with(".d.ts")
        || rel.ends_with(".d.mts")
        || rel.ends_with(".d.cts")
    {
        return true;
    }
    let file = rel.rsplit('/').next().unwrap_or(rel);
    if let Some((stem, ext)) = file.rsplit_once('.')
        && matches!(
            ext,
            "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs"
        )
        && matches!(stem, "index" | "server" | "app" | "main")
    {
        return true;
    }
    rel.split_once("/src/db/schema")
        .is_some_and(|(_, tail)| !tail.contains('/') && tail.ends_with(".ts"))
}

fn is_p5_scoped_path(rel: &str) -> bool {
    if rel.starts_with("extensions/")
        || rel.starts_with("app/apps/server/src/bots/")
        || rel.starts_with("app/apps/server/src/extensions/")
        || matches!(
            rel,
            "app/apps/web/src/routes/bots.tsx"
                | "app/packages/contracts/src/p45-templates.ts"
                | "app/apps/server/src/server.ts"
                | "app/apps/server/src/db/schema-p5.ts"
                | "app/apps/server/src/routes/bots.ts"
                | "app/apps/server/src/routes/bots-templates.ts"
                | "app/apps/server/src/routes/bots-p45.ts"
        )
    {
        return true;
    }
    if let Some(rest) = rel.strip_prefix("app/apps/web/src/components/bots/") {
        return !rest.contains('/') && (rest.ends_with(".ts") || rest.ends_with(".tsx"));
    }
    rel.strip_prefix("app/packages/contracts/src/p5-")
        .is_some_and(|rest| !rest.contains('/') && rest.ends_with(".ts"))
}

fn is_p5_primary_ui_path(rel: &str) -> bool {
    rel == "app/apps/web/src/routes/bots.tsx"
        || (rel.starts_with("app/apps/web/src/components/bots/")
            && rel.ends_with(".tsx")
            && !rel.contains("diagnostics-drawer"))
}

fn is_importer_source_allowlist(rel: &str) -> bool {
    rel == "app/packages/contracts/src/p45-templates.ts"
        || rel.starts_with("app/apps/server/src/bots/import/")
}
