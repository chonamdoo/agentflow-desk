use std::collections::BTreeSet;
use std::path::Path;

use crate::Violation;
use crate::comments::check_comments_and_doc_attrs;
use crate::diff::{FileDiff, FileStatus, HunkLine};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::manifests::check_cargo_toml_diff;

pub struct RuleContext {
    pub allow_legacy_ts: bool,
}

pub fn check_file_diff(
    file_diff: &FileDiff,
    content: Option<&str>,
    ctx: &RuleContext,
    violations: &mut Vec<Violation>,
) {
    check_secret_hygiene(file_diff, violations);
    check_legacy_ts_freeze(file_diff, ctx.allow_legacy_ts, violations);

    if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
        return;
    }

    let Some(path) = file_diff.new_path.as_deref() else {
        return;
    };
    let added_lines = file_diff.added_line_numbers();
    if added_lines.is_empty() {
        return;
    }

    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    if file_name == "Cargo.toml" {
        if let Some(src) = content {
            check_cargo_toml_diff(path, src, &added_lines, violations);
        }
        return;
    }

    if path.ends_with(".css") {
        check_css_design_system(path, file_diff, violations);
        return;
    }

    if is_android_strings_xml(path) {
        check_android_xml_ui_rules(path, file_diff, violations);
        return;
    }

    let Some(language) = Language::from_path(path) else {
        return;
    };
    let Some(src) = content else {
        return;
    };
    let lexed = lex_source(language, src);

    check_comments_and_doc_attrs(path, &lexed, &added_lines, violations);

    match language {
        Language::Rust => {
            check_rust_lint_suppression_and_unsafe(path, &lexed, &added_lines, violations);
            check_rust_skipped_tests(path, &lexed, &added_lines, violations);
            check_gpui_vertical_crush(path, &lexed, file_diff, &added_lines, violations);
            check_no_full_auto_or_allow_always(path, &lexed, &added_lines, violations);
            check_no_direct_ledger_write(path, &lexed, &added_lines, violations);
            check_provider_registry(path, &lexed, &added_lines, violations);
        }
        Language::TsJs { .. } => {
            check_ts_skipped_tests(path, &lexed, &added_lines, violations);
            check_no_new_use_effect(path, &lexed, &added_lines, violations);
        }
        Language::Kotlin => {
            check_kotlin_lint_suppression(path, &lexed, &added_lines, violations);
            check_kotlin_skipped_tests(path, &lexed, &added_lines, violations);
        }
        Language::Swift => {
            check_swift_skipped_tests(path, &lexed, &added_lines, violations);
        }
    }

    check_design_system_ssot(path, &lexed, &added_lines, violations);
    check_ui_copy(path, &lexed, &added_lines, violations);
    check_external_ref_names(path, &lexed, &added_lines, violations);
}

fn check_secret_hygiene(file_diff: &FileDiff, violations: &mut Vec<Violation>) {
    if file_diff.status == FileStatus::Deleted {
        return;
    }
    let Some(path) = file_diff.new_path.as_deref() else {
        return;
    };
    let Some(name) = Path::new(path).file_name().and_then(|n| n.to_str()) else {
        return;
    };
    if is_forbidden_secret_filename(name) {
        violations.push(Violation {
            rule: "AGENTS-SECRET-HYGIENE",
            path: path.to_string(),
            line: 1,
            message: format!("secret, certificate, or signing file is forbidden: {name}"),
        });
    }
}

pub fn is_forbidden_secret_filename(name: &str) -> bool {
    let mut lower = name.to_ascii_lowercase();
    loop {
        if let Some(stripped) = lower.strip_suffix('~') {
            lower = stripped.to_string();
            continue;
        }
        let mut stripped_any = false;
        for suffix in [".bak", ".old", ".orig", ".tmp", ".backup", ".swp"] {
            if let Some(stripped) = lower.strip_suffix(suffix) {
                lower = stripped.to_string();
                stripped_any = true;
                break;
            }
        }
        if !stripped_any {
            break;
        }
    }

    for ext in [
        ".pem",
        ".p12",
        ".pfx",
        ".p8",
        ".key",
        ".keystore",
        ".jks",
        ".ppk",
        ".crt",
        ".cer",
        ".der",
        ".mobileprovision",
        ".provisionprofile",
    ] {
        if lower.ends_with(ext) {
            return true;
        }
    }

    if matches!(
        lower.as_str(),
        "key.properties"
            | "keystore.properties"
            | ".env"
            | ".envrc"
            | ".git-credentials"
            | ".netrc"
            | ".npmrc"
            | ".pypirc"
            | "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "id_dsa"
            | "google-services.json"
            | "googleservice-info.plist"
    ) {
        return true;
    }

    if lower.starts_with(".env.") {
        let allowed_template = [".example", ".sample", ".template", ".dist"]
            .iter()
            .any(|ok| lower.ends_with(ok));
        if !allowed_template {
            return true;
        }
    }

    if lower.ends_with(".json")
        && (lower.starts_with("client_secret_")
            || lower.contains("auth")
            || lower.contains("credentials"))
    {
        return true;
    }

    false
}

fn check_legacy_ts_freeze(
    file_diff: &FileDiff,
    allow_legacy_ts: bool,
    violations: &mut Vec<Violation>,
) {
    if allow_legacy_ts || file_diff.status == FileStatus::Deleted {
        return;
    }
    let Some(path) = file_diff.new_path.as_deref() else {
        return;
    };
    if path.starts_with("app/apps/web/") {
        return;
    }
    if !(path.starts_with("app/apps/server/") || path.starts_with("app/apps/cli/")) {
        return;
    }
    if file_diff.status != FileStatus::Added && !file_diff.has_added_lines() {
        return;
    }
    let line = file_diff
        .added_line_numbers()
        .into_iter()
        .next()
        .unwrap_or(1);
    violations.push(Violation {
        rule: "ADR-0006-LEGACY-TS-FREEZE",
        path: path.to_string(),
        line,
        message: "legacy TypeScript server/cli is frozen (pass --allow-legacy-ts or ADR_ALLOW_LEGACY_TS=1 for explicit exceptions)".to_string(),
    });
}

fn check_rust_lint_suppression_and_unsafe(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;

        if has_rust_unsafe_code_item(code, lexed, line_no) {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: path.to_string(),
                line: line_no,
                message: "unsafe Rust code is forbidden".to_string(),
            });
        }
    }

    for attr in scan_rust_attributes(&lexed.code_no_strings, &lexed.code_only) {
        let start_line = lexed.line_of_offset(attr.start);
        let end_line = lexed.line_of_offset(attr.end.saturating_sub(1));
        let Some(line_no) = first_added_in_span(start_line, end_line, added_lines) else {
            continue;
        };

        let compact: String = attr
            .inner_no_strings
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();

        let (has_unsafe_weakening, has_other_suppression) = classify_rust_lint_attr(&compact);
        if has_unsafe_weakening {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: path.to_string(),
                line: line_no,
                message: "weakening unsafe_code lint via attribute is forbidden".to_string(),
            });
        }
        if has_other_suppression {
            violations.push(Violation {
                rule: "ADR-0001-LINT-SUPPRESSION",
                path: path.to_string(),
                line: line_no,
                message: "#[allow(...)] and #[expect(...)] lint suppressions are forbidden"
                    .to_string(),
            });
        }
    }
}

fn has_rust_unsafe_code_item(line_code: &str, lexed: &LexedFile, line_no: usize) -> bool {
    let bytes = line_code.as_bytes();
    let mut i = 0usize;
    while i + 6 <= bytes.len() {
        if &bytes[i..i + 6] == b"unsafe" && is_word_start(bytes, i) && is_word_end(bytes, i + 6) {
            let rest = line_code[i + 6..].trim_start();
            if rest.starts_with('{')
                || starts_with_keyword(rest, "fn")
                || starts_with_keyword(rest, "impl")
                || starts_with_keyword(rest, "trait")
                || starts_with_keyword(rest, "extern")
            {
                return true;
            }
            if rest.is_empty()
                && let Some(next_view) = lexed.line_view(line_no + 1)
            {
                let next_trimmed = next_view.code_no_strings.trim_start();
                if next_trimmed.starts_with('{')
                    || starts_with_keyword(next_trimmed, "fn")
                    || starts_with_keyword(next_trimmed, "impl")
                    || starts_with_keyword(next_trimmed, "trait")
                    || starts_with_keyword(next_trimmed, "extern")
                {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn classify_rust_lint_attr(compact: &str) -> (bool, bool) {
    let mut has_unsafe = false;
    let mut has_other = false;

    for target in extract_rust_attr_items(compact) {
        if let Some(args) =
            strip_attr_call(target, "allow").or_else(|| strip_attr_call(target, "expect"))
        {
            for arg in args.split(',').filter(|a| !a.is_empty()) {
                if arg == "unsafe_code" || arg.ends_with("::unsafe_code") {
                    has_unsafe = true;
                } else {
                    has_other = true;
                }
            }
        } else if let Some(args) = strip_attr_call(target, "warn") {
            for arg in args.split(',').filter(|a| !a.is_empty()) {
                if arg == "unsafe_code" || arg.ends_with("::unsafe_code") {
                    has_unsafe = true;
                }
            }
        }
    }

    (has_unsafe, has_other)
}

fn strip_attr_call<'a>(item: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("{name}(");
    if let Some(rest) = item.strip_prefix(&open) {
        return rest.strip_suffix(')');
    }
    let qualified = format!("::{name}(");
    if let Some(idx) = item.find(&qualified) {
        let rest = &item[idx + qualified.len()..];
        return rest.strip_suffix(')');
    }
    None
}

fn extract_rust_attr_items(compact: &str) -> Vec<&str> {
    if let Some(cfg_args) = strip_attr_call(compact, "cfg_attr") {
        let parts = split_top_level_parens(cfg_args);
        if parts.len() >= 2 {
            return parts[1..].to_vec();
        }
    }
    vec![compact]
}

fn check_rust_skipped_tests(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    for attr in scan_rust_attributes(&lexed.code_no_strings, &lexed.code_only) {
        let start_line = lexed.line_of_offset(attr.start);
        let end_line = lexed.line_of_offset(attr.end.saturating_sub(1));
        let Some(line_no) = first_added_in_span(start_line, end_line, added_lines) else {
            continue;
        };

        let compact: String = attr
            .inner_no_strings
            .chars()
            .filter(|c| !c.is_ascii_whitespace())
            .collect();

        if let Some(cfg_args) = strip_attr_call(&compact, "cfg_attr") {
            let parts = split_top_level_parens(cfg_args);
            let has_ignore = parts.iter().skip(1).any(|item| {
                *item == "ignore"
                    || item.starts_with("ignore=")
                    || item.ends_with("::ignore")
                    || item.contains("::ignore=")
            });
            if has_ignore {
                violations.push(Violation {
                    rule: "ADR-0001-NO-SKIPPED-TESTS",
                    path: path.to_string(),
                    line: line_no,
                    message: "#[cfg_attr(..., ignore)] conditional test skipping is forbidden"
                        .to_string(),
                });
            }
            continue;
        }

        if compact == "ignore" || compact.ends_with("::ignore") {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "bare #[ignore] without an #<issue> reference is forbidden".to_string(),
            });
            continue;
        }

        if (compact.starts_with("ignore=") || compact.contains("::ignore="))
            && !contains_issue_reference(attr.inner_with_strings)
        {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "#[ignore = \"...\"] must cite a tracked issue (#<number>)".to_string(),
            });
        }
    }
}

struct RustAttrSpan<'a> {
    start: usize,
    end: usize,
    inner_no_strings: &'a str,
    inner_with_strings: &'a str,
}

fn scan_rust_attributes<'a>(code_no_strings: &'a str, code_only: &'a str) -> Vec<RustAttrSpan<'a>> {
    let bytes = code_no_strings.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] != b'#' {
            pos += 1;
            continue;
        }
        let start = pos;
        let mut cursor = pos + 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) == Some(&b'!') {
            cursor += 1;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
        }
        if bytes.get(cursor) != Some(&b'[') {
            pos += 1;
            continue;
        }
        let inner_start = cursor + 1;
        let mut depth = 1usize;
        cursor = inner_start;
        while cursor < bytes.len() && depth > 0 {
            match bytes[cursor] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => {}
            }
            cursor += 1;
        }
        if depth == 0 {
            let inner_end = cursor - 1;
            out.push(RustAttrSpan {
                start,
                end: cursor,
                inner_no_strings: &code_no_strings[inner_start..inner_end],
                inner_with_strings: &code_only[inner_start..inner_end],
            });
            pos = cursor;
        } else {
            pos += 1;
        }
    }

    out
}

fn check_ts_skipped_tests(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let in_test_file = is_test_path(path);
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        if has_ts_skip_pattern(code, in_test_file) {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "skipping, focusing, or todo-marking tests is forbidden".to_string(),
            });
        }
    }
}

fn has_ts_skip_pattern(code: &str, in_test_file: bool) -> bool {
    for pat in [
        ".skip(",
        ".only(",
        ".todo(",
        ".skipIf(",
        ".runIf(",
        ".fixme(",
        ".skip.each",
        ".only.each",
        ".todo.each",
        ".skip.for",
        ".only.for",
        ".todo.for",
    ] {
        if code.contains(pat) {
            return true;
        }
    }

    for fn_name in ["xit", "xdescribe", "xtest", "fit", "fdescribe", "ftest"] {
        if contains_word_call(code, fn_name) {
            return true;
        }
    }

    let is_test_call_line = in_test_file
        || contains_word_call(code, "test")
        || contains_word_call(code, "it")
        || contains_word_call(code, "describe")
        || contains_word_call(code, "suite");
    if is_test_call_line && has_ts_option_skip_or_todo(code) {
        return true;
    }

    false
}

fn has_ts_option_skip_or_todo(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let slice = &code[i + 1..];
            let end = slice.find('}').unwrap_or(slice.len());
            let inner = &slice[..end];
            if has_object_prop_not_false(inner, "skip") || has_object_prop_true(inner, "todo") {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn has_object_prop_not_false(inner: &str, key: &str) -> bool {
    let bytes = inner.as_bytes();
    let kbytes = key.as_bytes();
    let mut i = 0usize;
    while i + kbytes.len() < bytes.len() {
        if &bytes[i..i + kbytes.len()] == kbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + kbytes.len())
        {
            let rest = inner[i + kbytes.len()..].trim_start();
            if let Some(after_colon) = rest.strip_prefix(':') {
                let val = after_colon.trim_start();
                if !val.is_empty() && !starts_with_keyword(val, "false") {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn has_object_prop_true(inner: &str, key: &str) -> bool {
    let bytes = inner.as_bytes();
    let kbytes = key.as_bytes();
    let mut i = 0usize;
    while i + kbytes.len() < bytes.len() {
        if &bytes[i..i + kbytes.len()] == kbytes
            && is_word_start(bytes, i)
            && is_word_end(bytes, i + kbytes.len())
        {
            let rest = inner[i + kbytes.len()..].trim_start();
            if let Some(after_colon) = rest.strip_prefix(':') {
                let val = after_colon.trim_start();
                if starts_with_keyword(val, "true") {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn check_kotlin_lint_suppression(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let annotations = find_kotlin_annotations(&view.code_no_strings);
        if annotations.iter().any(|name| {
            matches!(
                name.as_str(),
                "Suppress" | "SuppressLint" | "SuppressWarnings"
            )
        }) {
            violations.push(Violation {
                rule: "ADR-0001-LINT-SUPPRESSION",
                path: path.to_string(),
                line: line_no,
                message: "Kotlin @Suppress/@SuppressLint/@SuppressWarnings is forbidden"
                    .to_string(),
            });
        }
    }
}

fn check_kotlin_skipped_tests(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        let annotations = find_kotlin_annotations(code);
        let has_skip_annot = annotations.iter().any(|name| {
            name == "Ignore"
                || name == "Ignored"
                || name.starts_with("Disabled")
                || name.starts_with("EnabledIf")
                || name.starts_with("EnabledOn")
        });
        if has_skip_annot || has_kotlin_config_disabled(code) {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "Kotlin skipped or conditionally disabled test is forbidden".to_string(),
            });
        }
    }
}

fn find_kotlin_annotations(code: &str) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut names = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut cursor = start;
        while cursor < bytes.len() {
            let b = bytes[cursor];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':' {
                cursor += 1;
            } else {
                break;
            }
        }
        if cursor > start {
            let raw = &code[start..cursor];
            let without_use_site = raw.rsplit(':').next().unwrap_or(raw);
            let simple = without_use_site
                .rsplit('.')
                .next()
                .unwrap_or(without_use_site);
            if !simple.is_empty() {
                names.push(simple.to_string());
            }
        }
        i = cursor.max(i + 1);
    }
    names
}

fn has_kotlin_config_disabled(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i + 6 < bytes.len() {
        if &bytes[i..i + 6] == b"config" && is_word_start(bytes, i) && is_word_end(bytes, i + 6) {
            let rest = code[i + 6..].trim_start();
            if let Some(after_open) = rest.strip_prefix('(') {
                let end = after_open.find(')').unwrap_or(after_open.len());
                let compact: String = after_open[..end]
                    .chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect();
                if compact.contains("enabled=false") {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn check_swift_skipped_tests(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let code = &view.code_no_strings;
        if has_swift_skip_pattern(code) {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "Swift test skip or expected-failure trait is forbidden".to_string(),
            });
        }
    }
}

fn has_swift_skip_pattern(code: &str) -> bool {
    if contains_word_prefix(code, "XCTSkip")
        || contains_word(code, "XCTExpectFailure")
        || contains_word(code, "withKnownIssue")
    {
        return true;
    }
    if code.contains(".disabled(") || code.contains(".disabled)") || code.contains(".disabled,") {
        return true;
    }
    let compact: String = code.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    compact.contains(".enabled(if:false)")
}

fn check_ui_copy(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !is_ui_copy_target_path(path) {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    for lit in &lexed.strings {
        let Some(line_no) = first_added_in_span(lit.start_line, lit.end_line, added_lines) else {
            continue;
        };
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        if is_env_lookup_line(lexed, line_no) {
            continue;
        }
        if let Some(term) = find_forbidden_ui_copy_term(&lit.value) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: "ADR-0003-UI-COPY",
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "raw internal term {term:?} is forbidden in user-facing UI strings"
                ),
            });
        }
    }

    if matches!(lexed.language, Language::TsJs { is_jsx: true }) {
        for &line_no in added_lines {
            if reported_lines.contains(&line_no) {
                continue;
            }
            let Some(view) = lexed.line_view(line_no) else {
                continue;
            };
            for text in extract_jsx_text_segments(&view.code_no_strings) {
                if let Some(term) = find_forbidden_ui_copy_term(text) {
                    reported_lines.insert(line_no);
                    violations.push(Violation {
                        rule: "ADR-0003-UI-COPY",
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "raw internal term {term:?} is forbidden in user-facing UI text"
                        ),
                    });
                    break;
                }
            }
        }
    }
}

fn find_forbidden_ui_copy_term(text: &str) -> Option<&'static str> {
    ["상태 뿌리", "AFDESK_", "CODEDEN_", "AGY_HOME"]
        .into_iter()
        .find(|&term| text.contains(term))
}

fn check_external_ref_names(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !is_external_ref_target_path(path) {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    for lit in &lexed.strings {
        let Some(line_no) = first_added_in_span(lit.start_line, lit.end_line, added_lines) else {
            continue;
        };
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        if is_protocol_or_cookie_identifier(&lit.value) || is_env_lookup_line(lexed, line_no) {
            continue;
        }
        if let Some(brand) = find_external_ref_name(&lit.value) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "external reference product name {brand:?} is forbidden in UI strings"
                ),
            });
        }
    }

    if matches!(lexed.language, Language::TsJs { is_jsx: true }) {
        for &line_no in added_lines {
            if reported_lines.contains(&line_no) {
                continue;
            }
            let Some(view) = lexed.line_view(line_no) else {
                continue;
            };
            for text in extract_jsx_text_segments(&view.code_no_strings) {
                if let Some(brand) = find_external_ref_name(text) {
                    reported_lines.insert(line_no);
                    violations.push(Violation {
                        rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "external reference product name {brand:?} is forbidden in UI text"
                        ),
                    });
                    break;
                }
            }
        }
    }
}

fn find_external_ref_name(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    for (needle, label) in [
        ("codeden", "CodeDen"),
        ("openbot", "OpenBot"),
        ("opendesign", "OpenDesign"),
        ("orca", "Orca"),
        ("ego-browser", "ego-browser"),
        ("t3 code", "T3 Code"),
        ("t3code", "t3code"),
    ] {
        if contains_brand_term(&lower, needle, false) {
            return Some(label);
        }
    }
    ["Linear", "Cursor"]
        .into_iter()
        .find(|&label| contains_brand_term(text, label, true))
}

fn contains_brand_term(haystack: &str, needle: &str, reject_hyphen_or_colon: bool) -> bool {
    let hbytes = haystack.as_bytes();
    let nbytes = needle.as_bytes();
    if nbytes.is_empty() || hbytes.len() < nbytes.len() {
        return false;
    }
    let mut i = 0usize;
    while i + nbytes.len() <= hbytes.len() {
        if &hbytes[i..i + nbytes.len()] == nbytes {
            let start_ok = i == 0
                || !(hbytes[i - 1].is_ascii_alphanumeric()
                    || hbytes[i - 1] == b'_'
                    || (reject_hyphen_or_colon && matches!(hbytes[i - 1], b'-' | b':')));
            let end_idx = i + nbytes.len();
            let end_ok = end_idx >= hbytes.len()
                || !(hbytes[end_idx].is_ascii_alphanumeric()
                    || hbytes[end_idx] == b'_'
                    || (reject_hyphen_or_colon && matches!(hbytes[end_idx], b'-' | b':')));
            if start_ok && end_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_protocol_or_cookie_identifier(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.contains("set-cookie:")
        || lower.contains("codeden_")
        || lower.contains("openbot_")
        || lower.contains("@codeden/")
        || lower.starts_with("/api/")
        || lower.starts_with("x-codeden-")
}

fn check_android_xml_ui_rules(path: &str, file_diff: &FileDiff, violations: &mut Vec<Violation>) {
    if is_test_path(path) {
        return;
    }
    for (line_no, text) in file_diff.added_lines() {
        for segment in extract_jsx_text_segments(text) {
            if let Some(term) = find_forbidden_ui_copy_term(segment) {
                violations.push(Violation {
                    rule: "ADR-0003-UI-COPY",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "raw internal term {term:?} is forbidden in Android UI string resources"
                    ),
                });
            }
            if let Some(brand) = find_external_ref_name(segment) {
                violations.push(Violation {
                    rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "external reference product name {brand:?} is forbidden in Android UI string resources"
                    ),
                });
            }
        }
    }
}

fn check_design_system_ssot(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let is_gpui_target = is_gpui_design_system_target(path);
    let is_web_target = is_web_design_system_target(path);
    if !is_gpui_target && !is_web_target {
        return;
    }

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if has_hardcoded_color(&view.code_only, &view.code_no_strings, is_gpui_target) {
            violations.push(Violation {
                rule: "ADR-0008-DESIGN-SYSTEM-SSOT",
                path: path.to_string(),
                line: line_no,
                message: "hardcoded color literal is forbidden outside design-system SSOT modules"
                    .to_string(),
            });
        }
    }
}

fn check_css_design_system(path: &str, file_diff: &FileDiff, violations: &mut Vec<Violation>) {
    if !is_web_design_system_target(path) {
        return;
    }
    for (line_no, raw) in file_diff.added_lines() {
        let stripped = strip_inline_css_comments(raw);
        if has_hardcoded_color(&stripped, &stripped, false) {
            violations.push(Violation {
                rule: "ADR-0008-DESIGN-SYSTEM-SSOT",
                path: path.to_string(),
                line: line_no,
                message: "hardcoded color literal is forbidden outside app/apps/web/src/index.css"
                    .to_string(),
            });
        }
    }
}

fn has_hardcoded_color(code_only: &str, code_no_strings: &str, is_gpui: bool) -> bool {
    if contains_hex_color(code_only) {
        return true;
    }
    for fn_name in ["rgb", "rgba", "hsl", "hsla"] {
        if contains_hardcoded_color_fn(code_only, fn_name, is_gpui) {
            return true;
        }
    }
    if is_gpui && contains_word_brace(code_no_strings, "Rgba") {
        return true;
    }
    false
}

fn contains_hardcoded_color_fn(haystack: &str, fn_name: &str, is_gpui: bool) -> bool {
    let h = haystack.as_bytes();
    let w = fn_name.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let rest = haystack[i + w.len()..].trim_start();
            if let Some(after_open) = rest.strip_prefix('(') {
                let arg = after_open.trim_start();
                let is_hardcoded = if is_gpui {
                    arg.bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
                } else {
                    !arg.starts_with("var(")
                };
                if is_hardcoded {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn contains_hex_color(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            if prev_ok {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end].is_ascii_hexdigit() {
                    end += 1;
                }
                let hex_len = end - (i + 1);
                let next_ok = end >= bytes.len()
                    || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_');
                if (hex_len == 6 || hex_len == 8) && next_ok {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn check_gpui_vertical_crush(
    path: &str,
    lexed: &LexedFile,
    file_diff: &FileDiff,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/") || is_test_path(path) {
        return;
    }

    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if !view.code_no_strings.contains(".min_w_0()") {
            continue;
        }
        let Some(chain) = extract_gpui_div_chain(lexed, line_no) else {
            continue;
        };
        let has_guard = chain.contains(".min_w(px(")
            || chain.contains(".flex_1()")
            || chain.contains(".whitespace_nowrap()");
        if has_guard {
            continue;
        }
        if has_nearby_flex_shrink_0(lexed, file_diff, line_no) {
            violations.push(Violation {
                rule: "ADR-0001-GPUI-VERTICAL-CRUSH",
                path: path.to_string(),
                line: line_no,
                message: "bare .min_w_0() on div() next to .flex_shrink_0() causes Taffy vertical crush; add .min_w(px(...)), .flex_1(), or .whitespace_nowrap()".to_string(),
            });
        }
    }
}

fn extract_gpui_div_chain(lexed: &LexedFile, target_line: usize) -> Option<String> {
    let line_offset = lexed.line_start_offset(target_line)?;
    let line_view = lexed.line_view(target_line)?;
    let rel_pos = line_view.code_no_strings.find(".min_w_0()")?;
    let anchor = line_offset + rel_pos;
    let src = &lexed.code_no_strings;

    let window_start = lexed
        .line_start_offset(target_line.saturating_sub(12).max(1))
        .unwrap_or(0);
    let prefix = &src[window_start..anchor];

    let mut div_pos = None;
    let mut search_end = prefix.len();
    while let Some(idx) = prefix[..search_end].rfind("div()") {
        let abs = window_start + idx;
        if is_word_start(src.as_bytes(), abs) {
            let between = &src[abs + 5..anchor];
            if !between.contains(';')
                && !between.contains(".child(")
                && !between.contains(".children(")
                && balanced_non_negative_parens(between)
            {
                div_pos = Some(abs);
                break;
            }
        }
        search_end = idx;
    }

    let start = div_pos?;
    let window_end = lexed
        .line_start_offset(target_line + 12)
        .unwrap_or(src.len())
        .max(anchor);
    let suffix = &src[anchor..window_end.min(src.len())];

    let mut end_rel = suffix.len();
    let sbytes = suffix.as_bytes();
    let mut paren_depth = 0isize;
    let mut i = 0usize;
    while i < sbytes.len() {
        if paren_depth == 0
            && (suffix[i..].starts_with(".child(")
                || suffix[i..].starts_with(".children(")
                || sbytes[i] == b';')
        {
            end_rel = i;
            break;
        }
        match sbytes[i] {
            b'(' => paren_depth += 1,
            b')' => {
                if paren_depth == 0 {
                    end_rel = i;
                    break;
                }
                paren_depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }

    Some(src[start..anchor + end_rel].to_string())
}

fn balanced_non_negative_parens(s: &str) -> bool {
    let mut depth = 0isize;
    for b in s.bytes() {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn has_nearby_flex_shrink_0(lexed: &LexedFile, file_diff: &FileDiff, target_line: usize) -> bool {
    for hunk in &file_diff.hunks {
        let in_hunk = hunk.lines.iter().any(|l| match l {
            HunkLine::Added { line_no, .. } | HunkLine::Context { line_no, .. } => {
                *line_no == target_line
            }
            HunkLine::Removed { .. } => false,
        });
        if in_hunk {
            let hunk_has = hunk.lines.iter().any(|l| match l {
                HunkLine::Added { line_no, .. } | HunkLine::Context { line_no, .. } => lexed
                    .line_view(*line_no)
                    .is_some_and(|v| v.code_no_strings.contains(".flex_shrink_0()")),
                HunkLine::Removed { .. } => false,
            });
            if hunk_has {
                return true;
            }
        }
    }

    let start = target_line.saturating_sub(20).max(1);
    let end = (target_line + 20).min(lexed.lines.len());
    for line_no in start..=end {
        if let Some(view) = lexed.line_view(line_no)
            && view.code_no_strings.contains(".flex_shrink_0()")
        {
            return true;
        }
    }
    false
}

fn check_no_full_auto_or_allow_always(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with("server-rs/crates/af-desk-server/src/") || is_test_path(path) {
        return;
    }

    let is_agy_acp = path == "server-rs/crates/af-desk-server/src/agy_acp.rs";

    for lit in &lexed.strings {
        let Some(line_no) = first_added_in_span(lit.start_line, lit.end_line, added_lines) else {
            continue;
        };
        if lexed.is_line_in_test(line_no) {
            continue;
        }

        if lit.value == "--full-auto" || lit.value.contains("--full-auto") {
            violations.push(Violation {
                rule: "ADR-0011-0012-NO-FULL-AUTO-OR-ALLOW-ALWAYS",
                path: path.to_string(),
                line: line_no,
                message:
                    "unsupported --full-auto flag is forbidden in provider launch code (ADR-0012)"
                        .to_string(),
            });
            continue;
        }

        if is_agy_acp && (lit.value == "allow_always" || lit.value == "reject_always") {
            let line_code = lexed
                .line_view(line_no)
                .map(|v| v.code_only.as_str())
                .unwrap_or("");
            if !is_explicit_permission_rejection(line_code, &lit.value) {
                violations.push(Violation {
                    rule: "ADR-0011-0012-NO-FULL-AUTO-OR-ALLOW-ALWAYS",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "{:?} permission acceptance is forbidden in agy_acp.rs (ADR-0011)",
                        lit.value
                    ),
                });
            }
        }
    }
}

fn is_explicit_permission_rejection(line_code: &str, literal: &str) -> bool {
    let quoted = format!("\"{literal}\"");
    let compact: String = line_code
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    if compact.contains(&format!("!={quoted}")) || compact.contains(&format!("{quoted}!=")) {
        return true;
    }
    if compact.contains("!matches!(") && compact.contains(&quoted) {
        return true;
    }
    if (compact.contains(&format!("=={quoted}")) || compact.contains(&format!("eq({quoted})")))
        && (line_code.contains("continue")
            || line_code.contains("return None")
            || line_code.contains("return false")
            || line_code.contains("return Err("))
    {
        return true;
    }
    false
}

fn check_no_direct_ledger_write(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !is_server_crate_src_path(path) || is_test_path(path) {
        return;
    }

    let ledger_lines: BTreeSet<usize> = lexed
        .strings
        .iter()
        .filter(|lit| lit.value.contains("ledger.jsonl"))
        .flat_map(|lit| lit.start_line..=lit.end_line)
        .filter(|&line_no| !lexed.is_line_in_test(line_no))
        .collect();

    if ledger_lines.is_empty() {
        return;
    }

    let mut reported = BTreeSet::new();
    for &line_no in added_lines {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };

        if has_direct_file_write_call(&view.code_no_strings)
            && !is_readonly_open_options(&view.code_no_strings)
            && has_line_within(&ledger_lines, line_no, 6)
            && reported.insert(line_no)
        {
            violations.push(Violation {
                rule: "AGENTS-NO-DIRECT-LEDGER-WRITE",
                path: path.to_string(),
                line: line_no,
                message: "direct write to ledger.jsonl is forbidden; all state changes must go through af verbs".to_string(),
            });
            continue;
        }

        if ledger_lines.contains(&line_no) {
            let start = line_no.saturating_sub(6).max(1);
            let end = (line_no + 6).min(lexed.lines.len());
            let nearby_write = (start..=end).any(|candidate| {
                !lexed.is_line_in_test(candidate)
                    && lexed.line_view(candidate).is_some_and(|v| {
                        has_direct_file_write_call(&v.code_no_strings)
                            && !is_readonly_open_options(&v.code_no_strings)
                    })
            });
            if nearby_write && reported.insert(line_no) {
                violations.push(Violation {
                    rule: "AGENTS-NO-DIRECT-LEDGER-WRITE",
                    path: path.to_string(),
                    line: line_no,
                    message: "direct write to ledger.jsonl is forbidden; all state changes must go through af verbs".to_string(),
                });
            }
        }
    }
}

fn has_direct_file_write_call(code_no_strings: &str) -> bool {
    code_no_strings.contains("fs::write(")
        || code_no_strings.contains("File::create(")
        || code_no_strings.contains("File::create_new(")
        || code_no_strings.contains("File::options(")
        || contains_word(code_no_strings, "OpenOptions")
}

fn is_readonly_open_options(code_no_strings: &str) -> bool {
    contains_word(code_no_strings, "OpenOptions")
        && code_no_strings.contains(".read(true)")
        && !code_no_strings.contains(".write(true)")
        && !code_no_strings.contains(".append(true)")
        && !code_no_strings.contains(".create(true)")
        && !code_no_strings.contains(".create_new(true)")
        && !code_no_strings.contains(".truncate(true)")
}

fn has_line_within(lines: &BTreeSet<usize>, target: usize, radius: usize) -> bool {
    let start = target.saturating_sub(radius);
    let end = target.saturating_add(radius);
    lines.range(start..=end).next().is_some()
}

fn check_no_new_use_effect(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with("app/apps/web/src/") || is_test_path(path) {
        return;
    }

    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if contains_word_call(&view.code_no_strings, "useEffect") {
            violations.push(Violation {
                rule: "ADR-0001-NO-NEW-USEEFFECT",
                path: path.to_string(),
                line: line_no,
                message: "new useEffect() calls are forbidden in app/apps/web/src/".to_string(),
            });
        }
    }
}

fn check_provider_registry(
    path: &str,
    lexed: &LexedFile,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with("server-rs/crates/af-desk-server/src/")
        || path.starts_with("server-rs/crates/af-desk-server/src/providers/")
        || path == "server-rs/crates/af-desk-server/src/model_discovery.rs"
        || is_test_path(path)
    {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    for lit in &lexed.strings {
        let lower = lit.value.to_ascii_lowercase();
        if !matches!(
            lower.as_str(),
            "claude" | "claude-code" | "codex" | "agy" | "antigravity"
        ) {
            continue;
        }
        let Some(line_no) = first_added_in_span(lit.start_line, lit.end_line, added_lines) else {
            continue;
        };
        if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let next_line_code = lexed
            .line_view(line_no + 1)
            .map(|v| v.code_only.as_str())
            .unwrap_or("");
        if is_raw_provider_match_line(&view.code_only, next_line_code, &lit.raw) {
            reported_lines.insert(line_no);
            violations.push(Violation {
                rule: "ADR-0013-PROVIDER-REGISTRY",
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "raw provider string matching against {:?} is forbidden outside providers/; use SupportedProvider registry",
                    lit.value
                ),
            });
        }
    }
}

fn is_raw_provider_match_line(line_code: &str, next_line_code: &str, raw_lit: &str) -> bool {
    let compact: String = line_code
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
    if compact.contains(&format!("=={raw_lit}"))
        || compact.contains(&format!("{raw_lit}=="))
        || compact.contains(&format!("!={raw_lit}"))
        || compact.contains(&format!("{raw_lit}!="))
        || compact.contains(&format!("==Some({raw_lit})"))
        || compact.contains(&format!("!=Some({raw_lit})"))
        || compact.contains(&format!(".eq({raw_lit})"))
        || compact.contains(&format!(".eq_ignore_ascii_case({raw_lit})"))
    {
        return true;
    }
    if compact.contains("matches!(") && compact.contains(raw_lit) {
        return true;
    }
    if let Some(idx) = compact.find(raw_lit) {
        let after = &compact[idx + raw_lit.len()..];
        let trimmed_after = after.trim_start_matches(')');
        if trimmed_after.starts_with("=>")
            || trimmed_after.starts_with('|')
            || trimmed_after.starts_with("if")
        {
            return true;
        }
        let before = &compact[..idx];
        if before.ends_with('|') && (after.contains("=>") || after.is_empty()) {
            return true;
        }
        let next_trimmed = next_line_code.trim_start();
        if trimmed_after.is_empty()
            && (next_trimmed.starts_with('|') || next_trimmed.starts_with("=>"))
        {
            return true;
        }
    }
    false
}

fn is_server_crate_src_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("server-rs/crates/") else {
        return false;
    };
    let Some((_, after_crate)) = rest.split_once('/') else {
        return false;
    };
    after_crate.starts_with("src/") && path.ends_with(".rs")
}

fn is_gpui_design_system_target(path: &str) -> bool {
    if !path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/") || is_test_path(path) {
        return false;
    }
    if path == "experiments/desk-gpui/crates/desk-gpui/src/theme.rs"
        || path == "experiments/desk-gpui/crates/desk-gpui/src/ui_components.rs"
        || path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/ui_components/")
    {
        return false;
    }
    true
}

fn is_web_design_system_target(path: &str) -> bool {
    if !path.starts_with("app/apps/web/src/") || is_test_path(path) {
        return false;
    }
    if path == "app/apps/web/src/components/ui/design-system.ts"
        || path == "app/apps/web/src/index.css"
    {
        return false;
    }
    true
}

fn is_ui_copy_target_path(path: &str) -> bool {
    if is_test_path(path) {
        return false;
    }
    if path.starts_with("experiments/desk-gpui/") {
        if path.starts_with("experiments/desk-gpui/crates/desk-protocol/")
            || path.starts_with("experiments/desk-gpui/scripts/")
            || is_gpui_non_ui_host_file(path)
        {
            return false;
        }
        return true;
    }
    if path.starts_with("mobile/") {
        return !path.ends_with(".gradle.kts") && !path.ends_with(".gradle");
    }
    if path.starts_with("app/apps/web/") {
        return path.starts_with("app/apps/web/src/");
    }
    false
}

fn is_external_ref_target_path(path: &str) -> bool {
    if is_test_path(path) {
        return false;
    }
    if path.starts_with("experiments/desk-gpui/crates/desk-gpui/src/") {
        return !is_gpui_non_ui_host_file(path);
    }
    if path.starts_with("mobile/") {
        return !path.ends_with(".gradle.kts") && !path.ends_with(".gradle");
    }
    path.starts_with("app/apps/web/src/")
}

fn is_gpui_non_ui_host_file(path: &str) -> bool {
    let file_name = Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    matches!(
        file_name,
        "cli.rs"
            | "backend.rs"
            | "bench.rs"
            | "server_host.rs"
            | "remote_attach.rs"
            | "chat_transport.rs"
    )
}

fn is_android_strings_xml(path: &str) -> bool {
    path.starts_with("mobile/android/") && path.ends_with(".xml") && path.contains("/res/values")
}

fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file_name = Path::new(&lower)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    if lower.contains("/tests/")
        || lower.starts_with("tests/")
        || lower.contains("/test/")
        || lower.contains("/androidtest/")
        || lower.contains("/__tests__/")
        || lower.contains("/e2e/")
        || lower.contains("/fixtures/")
        || lower.contains("tests/")
    {
        return true;
    }

    file_name.ends_with("_test.rs")
        || file_name.ends_with("_tests.rs")
        || file_name.contains("_regressions")
        || file_name.contains(".test.")
        || file_name.contains(".spec.")
        || file_name.ends_with("test.kt")
        || file_name.ends_with("tests.kt")
        || file_name.ends_with("test.swift")
        || file_name.ends_with("tests.swift")
}

fn is_env_lookup_line(lexed: &LexedFile, line_no: usize) -> bool {
    let Some(view) = lexed.line_view(line_no) else {
        return false;
    };
    let code = &view.code_no_strings;
    code.contains("env::var(")
        || code.contains("env::var_os(")
        || code.contains("option_env!(")
        || code.contains("std::env::")
        || code.contains("System.getenv(")
        || code.contains("ProcessInfo.processInfo.environment")
        || code.contains("process.env.")
        || code.contains("import.meta.env.")
}

fn extract_jsx_text_segments(line: &str) -> Vec<&str> {
    let mut segments = Vec::new();
    let mut rest = line;
    while let Some(gt) = rest.find('>') {
        let after_gt = &rest[gt + 1..];
        let Some(lt) = after_gt.find('<') else {
            let trimmed = after_gt.trim();
            if !trimmed.is_empty() {
                segments.push(trimmed);
            }
            break;
        };
        let candidate = after_gt[..lt].trim();
        if !candidate.is_empty() {
            segments.push(candidate);
        }
        rest = &after_gt[lt..];
    }
    segments
}

fn strip_inline_css_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("*/") {
            rest = &after[end + 2..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn contains_issue_reference(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        if bytes[i] == b'#' && bytes[i + 1].is_ascii_digit() {
            return true;
        }
        i += 1;
    }
    false
}

fn split_top_level_parens(input: &str) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            return true;
        }
        i += 1;
    }
    false
}

fn contains_word_prefix(haystack: &str, prefix: &str) -> bool {
    let h = haystack.as_bytes();
    let p = prefix.as_bytes();
    if p.is_empty() || h.len() < p.len() {
        return false;
    }
    let mut i = 0usize;
    while i + p.len() <= h.len() {
        if &h[i..i + p.len()] == p && is_word_start(h, i) {
            return true;
        }
        i += 1;
    }
    false
}

fn contains_word_call(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let rest = haystack[i + w.len()..].trim_start();
            if rest.starts_with('(') {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn contains_word_brace(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let rest = haystack[i + w.len()..].trim_start();
            if rest.starts_with('{') {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn starts_with_keyword(text: &str, kw: &str) -> bool {
    let Some(rest) = text.strip_prefix(kw) else {
        return false;
    };
    rest.bytes()
        .next()
        .is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'_'))
}

fn is_word_start(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !(bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_')
}

fn is_word_end(bytes: &[u8], pos: usize) -> bool {
    pos >= bytes.len() || !(bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_')
}

fn first_added_in_span(
    start_line: usize,
    end_line: usize,
    added_lines: &BTreeSet<usize>,
) -> Option<usize> {
    added_lines.range(start_line..=end_line).next().copied()
}
