use std::collections::BTreeSet;

use crate::Violation;
use crate::lexer::{CommentKind, CommentSpan, ContainerKind, Language, LexedFile};
use crate::text::{first_added_in_span, is_word_end, is_word_start};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CommentViolationKind {
    LintSuppression,
    ExplanatoryComment,
    DocInBody,
    InnerDocInPrivateMod,
    DanglingDoc,
    NonPublicDoc,
}

impl CommentViolationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LintSuppression => "lint_suppression",
            Self::ExplanatoryComment => "explanatory_comment",
            Self::DocInBody => "doc_in_body",
            Self::InnerDocInPrivateMod => "inner_doc_in_private_mod",
            Self::DanglingDoc => "dangling_doc",
            Self::NonPublicDoc => "non_public_doc",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CommentFinding {
    pub path: String,
    pub line: usize,
    pub kind: CommentViolationKind,
    pub rule: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentLintOutcome {
    pub findings: Vec<CommentFinding>,
    pub used_hunk_fallback: bool,
}

struct DocCheckContext<'a> {
    path: &'a str,
    lexed: &'a LexedFile,
    start_byte: usize,
    end_byte: usize,
    is_inner: bool,
    line_no: usize,
}

pub fn check_comments_and_doc_attrs(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let mut findings = Vec::new();
    collect_comment_findings(path, lexed, added_lines, &mut findings);
    violations.extend(findings.into_iter().map(|finding| Violation {
        path: finding.path,
        line: finding.line,
        rule: finding.rule,
        message: finding.message,
    }));
}

pub fn collect_comment_findings(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    findings: &mut Vec<CommentFinding>,
) {
    let mut i = 0usize;
    while i < lexed.comments.len() {
        let comment = &lexed.comments[i];

        if comment.kind == CommentKind::DocLine {
            let group_start = i;
            let mut group_end = i;
            while group_end + 1 < lexed.comments.len()
                && lexed.comments[group_end + 1].kind == CommentKind::DocLine
                && lexed.comments[group_end + 1].start_line
                    == lexed.comments[group_end].end_line + 1
                && only_ws_between(
                    &lexed.normalized_source,
                    lexed.comments[group_end].end_byte,
                    lexed.comments[group_end + 1].start_byte,
                )
            {
                group_end += 1;
            }

            let first_added = (group_start..=group_end).find_map(|idx| {
                first_added_in_span(
                    lexed.comments[idx].start_line,
                    lexed.comments[idx].end_line,
                    added_lines,
                )
            });

            if let Some(line_no) = first_added {
                let first = &lexed.comments[group_start];
                let last = &lexed.comments[group_end];
                check_doc_comment(
                    &DocCheckContext {
                        path,
                        lexed,
                        start_byte: first.start_byte,
                        end_byte: last.end_byte,
                        is_inner: false,
                        line_no,
                    },
                    findings,
                );
            }

            i = group_end + 1;
            continue;
        }

        if let Some(line_no) =
            first_added_in_span(comment.start_line, comment.end_line, added_lines)
        {
            if is_comment_lint_suppression(lexed.language, &comment.content) {
                findings.push(CommentFinding {
                    rule: "ADR-0001-LINT-SUPPRESSION",
                    kind: CommentViolationKind::LintSuppression,
                    path: path.to_string(),
                    line: line_no,
                    message: "lint suppression directive in comment is forbidden".to_string(),
                });
            } else if comment.kind.is_doc() {
                check_doc_comment(
                    &DocCheckContext {
                        path,
                        lexed,
                        start_byte: comment.start_byte,
                        end_byte: comment.end_byte,
                        is_inner: comment.kind.is_inner_doc(),
                        line_no,
                    },
                    findings,
                );
            } else {
                check_inline_or_block_comment(path, lexed.language, comment, line_no, findings);
            }
        }

        i += 1;
    }

    if matches!(lexed.language, Language::Rust) {
        check_rust_doc_attributes(path, lexed, added_lines, findings);
    }
}

fn check_inline_or_block_comment(
    path: &str,
    language: Language,
    comment: &CommentSpan,
    line_no: usize,
    findings: &mut Vec<CommentFinding>,
) {
    if is_allowed_non_doc_comment(language, comment) {
        return;
    }
    findings.push(CommentFinding {
        rule: "ADR-0001-NO-COMMENTS",
        kind: CommentViolationKind::ExplanatoryComment,
        path: path.to_string(),
        line: line_no,
        message: "explanatory comment is forbidden (only license headers, formatter directives, standalone URLs/spec pointers, or cited VENDOR/OS/KERNEL/PROTOCOL tags are allowed)".to_string(),
    });
}

fn check_doc_comment(ctx: &DocCheckContext<'_>, findings: &mut Vec<CommentFinding>) {
    if ctx.lexed.is_in_body(ctx.start_byte) {
        findings.push(CommentFinding {
            rule: "ADR-0001-NO-COMMENTS",
            kind: CommentViolationKind::DocInBody,
            path: ctx.path.to_string(),
            line: ctx.line_no,
            message: "doc comment is forbidden inside function/init/getter/closure body"
                .to_string(),
        });
        return;
    }

    if ctx.is_inner {
        if ctx.lexed.innermost_container(ctx.start_byte) == Some(ContainerKind::PrivateMod) {
            findings.push(CommentFinding {
                rule: "ADR-0001-NO-COMMENTS",
                kind: CommentViolationKind::InnerDocInPrivateMod,
                path: ctx.path.to_string(),
                line: ctx.line_no,
                message: "inner doc comment is forbidden inside non-pub module".to_string(),
            });
        }
        return;
    }

    let Some(decl) = find_following_declaration(ctx.lexed, ctx.end_byte) else {
        findings.push(CommentFinding {
            rule: "ADR-0001-NO-COMMENTS",
            kind: CommentViolationKind::DanglingDoc,
            path: ctx.path.to_string(),
            line: ctx.line_no,
            message: "dangling doc comment without a following declaration is forbidden"
                .to_string(),
        });
        return;
    };

    match ctx.lexed.language {
        Language::Rust => {
            if is_allowed_rust_doc_target(ctx.lexed, &decl) {
                return;
            }
            findings.push(CommentFinding {
                rule: "ADR-0001-NO-COMMENTS",
                kind: CommentViolationKind::NonPublicDoc,
                path: ctx.path.to_string(),
                line: ctx.line_no,
                message: "doc comment in Rust is only allowed on pub items, pub enum variants, pub trait items, impl Trait for items, or #[macro_export] macros".to_string(),
            });
        }
        Language::TsJs { .. } | Language::Kotlin | Language::Swift => {
            if has_explicit_non_public_visibility(ctx.lexed.language, decl.remainder) {
                findings.push(CommentFinding {
                    rule: "ADR-0001-NO-COMMENTS",
                    kind: CommentViolationKind::NonPublicDoc,
                    path: ctx.path.to_string(),
                    line: ctx.line_no,
                    message: "doc comment is forbidden on private/fileprivate/internal declaration"
                        .to_string(),
                });
            }
        }
        Language::Python => {}
    }
}

struct FollowingDecl<'a> {
    offset: usize,
    has_macro_export: bool,
    remainder: &'a str,
}

fn find_following_declaration<'a>(
    lexed: &'a LexedFile,
    start_after: usize,
) -> Option<FollowingDecl<'a>> {
    let src = &lexed.code_only;
    let bytes = src.as_bytes();
    let mut pos = start_after;
    let mut has_macro_export = false;

    loop {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            return None;
        }

        match lexed.language {
            Language::Rust => {
                if bytes[pos] == b'#' && bytes.get(pos + 1) == Some(&b'[') {
                    let attr_start = pos;
                    let next_pos = consume_rust_attr(src, pos)?;
                    let attr_text = &src[attr_start..next_pos];
                    if is_macro_export_attr(attr_text) {
                        has_macro_export = true;
                    }
                    pos = next_pos;
                    continue;
                }
            }
            Language::TsJs { .. } | Language::Kotlin | Language::Swift => {
                if bytes[pos] == b'@' {
                    let next_pos = consume_at_annotation(src, pos)?;
                    pos = next_pos;
                    continue;
                }
            }
            Language::Python => {}
        }
        break;
    }

    if pos >= bytes.len() || matches!(bytes[pos], b'}' | b';' | b')' | b']') {
        return None;
    }

    Some(FollowingDecl {
        offset: pos,
        has_macro_export,
        remainder: &src[pos..],
    })
}

fn consume_rust_attr(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut pos = start + 1;
    if bytes.get(pos) == Some(&b'!') {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'[') {
        return None;
    }
    pos += 1;
    let mut depth = 1usize;
    let mut in_string = false;
    while pos < bytes.len() && depth > 0 {
        let b = bytes[pos];
        if in_string {
            if b == b'\\' {
                pos += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
            pos += 1;
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        pos += 1;
    }
    if depth == 0 { Some(pos) } else { None }
}

fn is_macro_export_attr(attr_text: &str) -> bool {
    let compact: String = attr_text
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    compact == "#[macro_export]" || compact.starts_with("#[macro_export(")
}

fn consume_at_annotation(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'@') {
        return None;
    }
    let mut pos = start + 1;
    if bytes.get(pos) == Some(&b'[') {
        return consume_bracket_group(src, pos);
    }
    let name_start = pos;
    while pos < bytes.len() {
        let b = bytes[pos];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':' {
            pos += 1;
        } else {
            break;
        }
    }
    if pos == name_start {
        return None;
    }
    if bytes.get(pos) == Some(&b'[') && bytes.get(pos.saturating_sub(1)) == Some(&b':') {
        return consume_bracket_group(src, pos);
    }
    let mut paren_check = pos;
    while paren_check < bytes.len() && matches!(bytes[paren_check], b' ' | b'\t') {
        paren_check += 1;
    }
    if bytes.get(paren_check) == Some(&b'(') {
        pos = paren_check + 1;
        let mut depth = 1usize;
        let mut quote: Option<u8> = None;
        while pos < bytes.len() && depth > 0 {
            let b = bytes[pos];
            if let Some(q) = quote {
                if b == b'\\' {
                    pos += 2;
                    continue;
                }
                if b == q {
                    quote = None;
                }
                pos += 1;
                continue;
            }
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            pos += 1;
        }
    }
    Some(pos)
}

fn consume_bracket_group(src: &str, open_pos: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(open_pos) != Some(&b'[') {
        return None;
    }
    let mut pos = open_pos + 1;
    let mut depth = 1usize;
    let mut quote: Option<u8> = None;
    while pos < bytes.len() && depth > 0 {
        let b = bytes[pos];
        if let Some(q) = quote {
            if b == b'\\' {
                pos += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            pos += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => {}
        }
        pos += 1;
    }
    if depth == 0 { Some(pos) } else { None }
}

fn is_allowed_rust_doc_target(lexed: &LexedFile, decl: &FollowingDecl<'_>) -> bool {
    if decl.has_macro_export {
        return true;
    }
    if matches!(
        lexed.innermost_container(decl.offset),
        Some(ContainerKind::PubEnum | ContainerKind::PubTrait | ContainerKind::TraitImpl)
    ) {
        return true;
    }
    starts_with_bare_pub(decl.remainder)
}

fn starts_with_bare_pub(remainder: &str) -> bool {
    let Some(rest) = remainder.strip_prefix("pub") else {
        return false;
    };
    let Some(next) = rest.chars().next() else {
        return false;
    };
    if next.is_ascii_alphanumeric() || next == '_' {
        return false;
    }
    let after_ws = rest.trim_start();
    !after_ws.starts_with('(')
}

fn has_explicit_non_public_visibility(language: Language, remainder: &str) -> bool {
    let trimmed = remainder.trim_start();
    if matches!(language, Language::TsJs { .. }) && trimmed.starts_with('#') {
        return true;
    }

    let bytes = trimmed.as_bytes();
    let mut pos = 0usize;
    let mut saw_public_or_open = false;
    let mut saw_swift_setter_restriction = false;

    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        if bytes[pos] == b'@' {
            let Some(next_pos) = consume_at_annotation(trimmed, pos) else {
                break;
            };
            pos = next_pos;
            continue;
        }
        if !bytes[pos].is_ascii_alphabetic() && bytes[pos] != b'_' {
            break;
        }
        let word_start = pos;
        while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') {
            pos += 1;
        }
        let word = &trimmed[word_start..pos];

        match word {
            "public" | "open" | "export" => {
                saw_public_or_open = true;
            }
            "private" | "fileprivate" | "internal" => {
                if matches!(language, Language::Swift) && is_swift_setter_modifier(trimmed, pos) {
                    saw_swift_setter_restriction = true;
                    pos = skip_paren_group(trimmed, pos);
                    continue;
                }
                return true;
            }
            "protected" | "static" | "async" | "abstract" | "override" | "final" | "readonly"
            | "declare" | "default" | "suspend" | "inline" | "infix" | "operator" | "tailrec"
            | "external" | "data" | "sealed" | "value" | "inner" | "const" | "lateinit"
            | "expect" | "actual" | "nonisolated" | "mutating" | "nonmutating" | "weak"
            | "unowned" | "lazy" | "indirect" | "convenience" | "required" | "dynamic"
            | "optional" => {}
            _ => break,
        }
    }

    saw_swift_setter_restriction && !saw_public_or_open
}

fn is_swift_setter_modifier(src: &str, pos: usize) -> bool {
    let rest = src[pos..].trim_start();
    let Some(after_open) = rest.strip_prefix('(') else {
        return false;
    };
    let after_set = after_open.trim_start();
    let Some(after_word) = after_set.strip_prefix("set") else {
        return false;
    };
    after_word.trim_start().starts_with(')')
}

fn skip_paren_group(src: &str, mut pos: usize) -> usize {
    let bytes = src.as_bytes();
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if bytes.get(pos) != Some(&b'(') {
        return pos;
    }
    pos += 1;
    let mut depth = 1usize;
    while pos < bytes.len() && depth > 0 {
        match bytes[pos] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        pos += 1;
    }
    pos
}

fn check_rust_doc_attributes(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    findings: &mut Vec<CommentFinding>,
) {
    let code = &lexed.code_no_strings;
    let bytes = code.as_bytes();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] != b'#' {
            pos += 1;
            continue;
        }
        let attr_start = pos;
        let mut cursor = pos + 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let is_inner = bytes.get(cursor) == Some(&b'!');
        if is_inner {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
        }
        if bytes.get(cursor) != Some(&b'[') {
            pos += 1;
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if !code[cursor..].starts_with("doc") {
            pos += 1;
            continue;
        }
        cursor += 3;
        if bytes
            .get(cursor)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            pos += 1;
            continue;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            pos += 1;
            continue;
        }

        let Some(attr_end) = consume_rust_attr(&lexed.code_only, attr_start) else {
            pos += 1;
            continue;
        };

        let start_line = lexed.line_of_offset(attr_start);
        let end_line = lexed.line_of_offset(attr_end.saturating_sub(1));
        if let Some(line_no) = first_added_in_span(start_line, end_line, added_lines) {
            check_doc_comment(
                &DocCheckContext {
                    path,
                    lexed,
                    start_byte: attr_start,
                    end_byte: attr_end,
                    is_inner,
                    line_no,
                },
                findings,
            );
        }

        pos = attr_end;
    }
}

pub fn is_comment_lint_suppression(language: Language, content: &str) -> bool {
    let lower = content.to_ascii_lowercase();
    match language {
        Language::TsJs { .. } => {
            lower.contains("eslint-disable")
                || lower.contains("biome-ignore")
                || content.contains("@ts-ignore")
                || content.contains("@ts-expect-error")
                || content.contains("@ts-nocheck")
        }
        Language::Swift => lower.contains("swiftlint:disable"),
        Language::Python => {
            let compact: String = lower.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            contains_ascii_word(&lower, "noqa")
                || compact.contains("type:ignore")
                || compact.contains("pyright:ignore")
                || compact.contains("pyre-ignore")
        }
        Language::Rust | Language::Kotlin => false,
    }
}

fn contains_ascii_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = haystack[pos..].find(needle) {
        let idx = pos + rel;
        let end = idx + needle.len();
        if is_word_start(bytes, idx) && is_word_end(bytes, end) {
            return true;
        }
        pos = idx + 1;
    }
    false
}

fn is_allowed_non_doc_comment(language: Language, comment: &CommentSpan) -> bool {
    if matches!(language, Language::TsJs { .. }) && is_ts_triple_slash_reference(&comment.raw) {
        return true;
    }
    if matches!(language, Language::Swift)
        && comment.start_line == 1
        && is_swift_tools_version_directive(&comment.raw)
    {
        return true;
    }
    let trimmed = comment.content.trim();
    if trimmed.is_empty() {
        return false;
    }
    if is_license_header(trimmed)
        || is_pure_formatter_directive(trimmed)
        || is_external_constraint_tag(trimmed)
        || is_url_or_concise_pointer(trimmed)
    {
        return true;
    }
    false
}

fn is_swift_tools_version_directive(raw: &str) -> bool {
    let Some(after_slashes) = raw.strip_prefix("//") else {
        return false;
    };
    let Some(version) = after_slashes.trim().strip_prefix("swift-tools-version:") else {
        return false;
    };
    let version = version.trim();
    !version.is_empty()
        && version
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn is_ts_triple_slash_reference(raw: &str) -> bool {
    let Some(after_slashes) = raw.strip_prefix("///") else {
        return false;
    };
    let trimmed = after_slashes.trim();
    trimmed.starts_with("<reference ") && trimmed.ends_with("/>")
}

fn is_license_header(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("spdx-license-identifier:")
        || lower.starts_with("copyright ")
        || lower.contains("copyright (c)")
        || lower.contains("copyright ©")
        || lower.contains("licensed under the ")
        || lower.contains("permission is hereby granted, free of charge")
        || lower.contains("redistribution and use in source")
}

fn is_pure_formatter_directive(text: &str) -> bool {
    matches!(
        text,
        "prettier-ignore" | "prettier-ignore-start" | "prettier-ignore-end" | "rustfmt::skip"
    )
}

fn is_external_constraint_tag(text: &str) -> bool {
    let joined = text
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let rest = joined
        .strip_prefix("VENDOR(")
        .or_else(|| joined.strip_prefix("OS("))
        .or_else(|| joined.strip_prefix("KERNEL("))
        .or_else(|| joined.strip_prefix("PROTOCOL("));
    let Some(after_open) = rest else {
        return false;
    };
    let Some(close_idx) = after_open.find(')') else {
        return false;
    };
    let target = after_open[..close_idx].trim();
    if target.is_empty() {
        return false;
    }
    let after_close = &after_open[close_idx + 1..];
    let Some(reason) = after_close.strip_prefix(':') else {
        return false;
    };
    let reason = reason.trim();
    if reason.is_empty() {
        return false;
    }
    has_external_citation(reason)
}

fn has_external_citation(text: &str) -> bool {
    if contains_url(text) || contains_radar_url(text) {
        return true;
    }
    if contains_rfc_citation(text)
        || contains_cve_citation(text)
        || contains_posix_word(text)
        || contains_fb_citation(text)
    {
        return true;
    }
    false
}

fn contains_url(text: &str) -> bool {
    for scheme in ["https://", "http://"] {
        if let Some(idx) = text.find(scheme) {
            let after = &text[idx + scheme.len()..];
            if after.chars().next().is_some_and(|c| !c.is_whitespace()) {
                return true;
            }
        }
    }
    false
}

fn contains_radar_url(text: &str) -> bool {
    let Some(idx) = text.find("rdar://") else {
        return false;
    };
    let after = &text[idx + 7..];
    after
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
}

fn contains_rfc_citation(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 3 < bytes.len() {
        let is_rfc = bytes[i].eq_ignore_ascii_case(&b'r')
            && bytes[i + 1].eq_ignore_ascii_case(&b'f')
            && bytes[i + 2].eq_ignore_ascii_case(&b'c');
        if is_rfc && is_word_start(bytes, i) {
            let mut j = i + 3;
            if bytes.get(j) == Some(&b' ') || bytes.get(j) == Some(&b'-') {
                while bytes.get(j) == Some(&b' ') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'-') {
                    j += 1;
                }
                if bytes.get(j).is_some_and(u8::is_ascii_digit) {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn contains_cve_citation(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 12 < bytes.len() {
        if bytes[i..].starts_with(b"CVE-") && is_word_start(bytes, i) {
            let rest = &bytes[i + 4..];
            if rest.len() >= 9
                && rest[0..4].iter().all(u8::is_ascii_digit)
                && rest[4] == b'-'
                && rest[5..9].iter().all(u8::is_ascii_digit)
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn contains_posix_word(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 5 <= bytes.len() {
        if &bytes[i..i + 5] == b"POSIX" && is_word_start(bytes, i) && is_word_end(bytes, i + 5) {
            return true;
        }
        i += 1;
    }
    false
}

fn contains_fb_citation(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 3 <= bytes.len() {
        if &bytes[i..i + 2] == b"FB" && is_word_start(bytes, i) && bytes[i + 2].is_ascii_digit() {
            let mut end = i + 2;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if is_word_end(bytes, end) {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_url_or_concise_pointer(text: &str) -> bool {
    let lines: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return false;
    }
    lines.into_iter().all(is_pointer_line)
}

fn is_pointer_line(line: &str) -> bool {
    let mut rest = line.trim().trim_end_matches('.');
    if rest.is_empty() {
        return false;
    }

    rest = strip_optional_pointer_prefix(rest);
    if rest.is_empty() {
        return false;
    }

    let raw_tokens: Vec<&str> = rest
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '·'))
        .filter(|t| !t.is_empty())
        .collect();
    if raw_tokens.is_empty() {
        return false;
    }

    let mut idx = 0usize;
    let mut ref_count = 0usize;
    while idx < raw_tokens.len() {
        let tok = raw_tokens[idx].trim_matches(|c| matches!(c, '(' | ')' | '[' | ']'));
        if tok.is_empty() {
            idx += 1;
            continue;
        }
        if tok.eq_ignore_ascii_case("and") || tok == "&" || tok == "/" {
            idx += 1;
            continue;
        }
        if tok.eq_ignore_ascii_case("RFC") {
            let Some(next) = raw_tokens.get(idx + 1) else {
                return false;
            };
            let next_clean = next.trim_matches(|c| matches!(c, '(' | ')' | '.'));
            if next_clean.is_empty() || !next_clean.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            ref_count += 1;
            idx += 2;
            if let Some(sec) = raw_tokens.get(idx)
                && is_section_token(sec)
            {
                idx += 1;
            }
            continue;
        }
        if tok.eq_ignore_ascii_case("SPEC") || tok.eq_ignore_ascii_case("CONTRACTS.md") {
            if let Some(sec) = raw_tokens.get(idx + 1)
                && is_section_token(sec)
            {
                ref_count += 1;
                idx += 2;
                continue;
            }
            return false;
        }
        if is_standalone_ref_token(tok) {
            ref_count += 1;
            idx += 1;
            if let Some(sec) = raw_tokens.get(idx)
                && is_section_token(sec)
            {
                idx += 1;
            }
            continue;
        }
        return false;
    }

    ref_count > 0
}

fn strip_optional_pointer_prefix(s: &str) -> &str {
    let lower = s.to_ascii_lowercase();
    for prefix in [
        "tracked in:",
        "tracked in ",
        "source:",
        "source ",
        "refs:",
        "refs ",
        "ref:",
        "ref ",
        "see:",
        "see ",
        "per:",
        "per ",
        "from:",
        "from ",
        "cf.:",
        "cf. ",
    ] {
        if lower.starts_with(prefix) {
            return s[prefix.len()..].trim();
        }
    }
    s
}

fn is_standalone_ref_token(tok: &str) -> bool {
    if is_url_token(tok) || is_issue_token(tok) || is_adr_token(tok) {
        return true;
    }
    if let Some(rest) = tok.strip_prefix("RFC-")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = tok.strip_prefix("CVE-") {
        let parts: Vec<&str> = rest.split('-').collect();
        if parts.len() == 2
            && parts[0].len() == 4
            && parts[0].bytes().all(|b| b.is_ascii_digit())
            && parts[1].len() >= 4
            && parts[1].bytes().all(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    if let Some(rest) = tok.strip_prefix("FB")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if let Some(rest) = tok.strip_prefix("rdar://")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }
    false
}

fn is_url_token(tok: &str) -> bool {
    for scheme in ["https://", "http://"] {
        if let Some(rest) = tok.strip_prefix(scheme) {
            return !rest.is_empty() && !rest.chars().any(char::is_whitespace);
        }
    }
    false
}

fn is_adr_token(tok: &str) -> bool {
    let Some(rest) = tok.strip_prefix("ADR-") else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
}

fn is_issue_token(tok: &str) -> bool {
    if let Some(num) = tok.strip_prefix('#') {
        return !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some((repo, num)) = tok.split_once('#') {
        let valid_repo = repo.contains('/')
            && repo
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'));
        return valid_repo && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn is_section_token(tok: &str) -> bool {
    let clean = tok.trim_matches(|c| matches!(c, '(' | ')' | ','));
    let Some(rest) = clean.strip_prefix('§') else {
        return false;
    };
    !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}

fn only_ws_between(src: &str, start: usize, end: usize) -> bool {
    start <= end && end <= src.len() && src[start..end].bytes().all(|b| b.is_ascii_whitespace())
}
