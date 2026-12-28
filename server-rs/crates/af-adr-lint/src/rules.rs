use std::collections::BTreeSet;
use std::path::Path;

use crate::Violation;
use crate::comments::check_comments_and_doc_attrs;
use crate::common_tokens::{
    check_android_common_tokens, check_ios_common_tokens, check_web_css_common_tokens,
    check_web_ts_common_tokens,
};
use crate::design_values::check_gpui_direct_design_values;
use crate::diff::{FileDiff, FileStatus, HunkLine};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::manifests::check_cargo_toml_diff;
use crate::spacing_values::{
    check_android_direct_spacing_values, check_ios_direct_spacing_values,
    check_web_css_direct_spacing_values, check_web_direct_spacing_values,
};
use crate::text::{first_added_in_span, is_word_end, is_word_start, split_top_level};

mod doc_refs;
mod ds_shared_parts;
mod g1_pending;
mod gallery_pending;
mod provider_names;
mod server_test_time;
mod unrun_tests;

pub(crate) use doc_refs::check_doc_refs_repo_with_tracked;
pub use doc_refs::{
    DOC_REFS_LIST, DOC_REFS_RULE, DOC_REFS_RULE_SOURCE, DocRefFinding, DocReference,
    check_doc_refs_list_diff, check_doc_refs_repo, check_doc_refs_state, code_spans,
    collect_doc_ref_findings, is_external_prefix, parse_doc_reference, render_doc_ref_pending,
    tracked_files,
};
pub use ds_shared_parts::{
    CanonicalPartState, DS_GUARD_DISABLE_ENV, DS_PART_MOUNTED_RULE, DS_SHARED_PARTS_LIST,
    DS_SHARED_PARTS_MANIFEST, DS_SHARED_PARTS_RULE, DS_SHARED_PARTS_RULE_SOURCE,
    UNSHIP_TRIGGER as DS_SHARED_PARTS_UNSHIP_TRIGGER, check_ds_parts_mounted_state,
    check_ds_shared_parts_list_diff, check_ds_shared_parts_state, count_duplicate_declarations,
    has_canonical_symbol_declaration, has_live_mount_call,
    is_disabled_with as ds_guard_is_disabled_with, parse_shared_parts_manifest,
    should_check_mounts_for_diff,
};
pub(crate) use ds_shared_parts::{
    DsDiffContext, StagedOverlay, check_ds_shared_parts_repo_with_tracked,
    is_disabled as ds_guard_is_disabled,
};
pub use g1_pending::check_g1_pending_list;
pub use gallery_pending::check_gallery_pending_list;
pub(crate) use provider_names::check_provider_names_repo_with_tracked;
pub use provider_names::{
    PROVIDER_NAMES_LIST, PROVIDER_NAMES_RULE, PROVIDER_NAMES_RULE_SOURCE, PROVIDER_REGISTRY_SOURCE,
    check_provider_names_list_diff, check_provider_names_repo, render_provider_names_pending,
    scan_provider_names,
};
pub use server_test_time::{
    DISABLE_ENV as SERVER_TEST_TIME_DISABLE_ENV, NESTED_CARGO_TEST_RULE, NESTED_CARGO_TESTS_LIST,
    SERVER_TEST_TIME_RULE_SOURCE, STANDALONE_TEST_RULE, STANDALONE_TESTS_LIST,
    UNSHIP_TRIGGER as SERVER_TEST_TIME_UNSHIP_TRIGGER, check_server_test_time_lists_diff,
    check_server_test_time_repo, find_nested_cargo_line, parse_feature_gated_tests,
    parse_suite_merged_names, scan_nested_cargo_tests, scan_standalone_server_tests,
};
pub use unrun_tests::{check_unrun_tests_list_diff, check_unrun_tests_repo};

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

    let is_manifest_or_special = file_name == "Cargo.toml"
        || path.ends_with(".css")
        || is_android_strings_xml(path)
        || path.ends_with(".py")
        || path.ends_with(".html")
        || path.ends_with(".htm");
    let language = (!is_manifest_or_special)
        .then(|| Language::from_path(path))
        .flatten();
    if let Some(src) = content
        && language.is_none()
    {
        crate::repo_guards::bot_walls::scan_changed_file_for_bot_walls(path, src, violations);
    }

    if file_name == "Cargo.toml" {
        if let Some(src) = content {
            check_cargo_toml_diff(path, src, &added_lines, violations);
        }
        return;
    }

    if path.ends_with(".css") {
        check_css_design_system(path, file_diff, violations);
        check_web_css_direct_spacing_values(path, file_diff, violations);
        check_web_css_common_tokens(path, file_diff, content, violations);
        return;
    }

    if is_android_strings_xml(path) {
        check_android_xml_ui_rules(path, file_diff, violations);
        return;
    }

    if path.ends_with(".py") {
        check_python_lint_suppression(path, file_diff, content, &added_lines, violations);
        return;
    }

    if path.ends_with(".html") || path.ends_with(".htm") {
        check_document_external_ref_names(path, file_diff, violations);
        return;
    }

    if matches!(
        path,
        "docs/adr/0008-design-system-ssot-and-shared-components.md"
            | "REVIEW.md"
            | ".github/pull_request_template.md"
    ) || (path.starts_with("docs/design/nara/") && path.ends_with(".md"))
    {
        check_document_external_ref_names(path, file_diff, violations);
    }

    crate::w7b1_ratchets::check_capability_not_built_diff(file_diff, content, violations);

    let Some(language) = language else {
        return;
    };
    let Some(src) = content else {
        return;
    };
    let lexed = lex_source(language, src);
    crate::repo_guards::bot_walls::scan_changed_file_for_bot_walls_with_lex(
        path,
        src,
        Some(&lexed),
        violations,
    );

    check_comments_and_doc_attrs(path, &lexed, &added_lines, violations);

    match language {
        Language::Rust => {
            check_rust_lint_suppression_and_unsafe(path, &lexed, &added_lines, violations);
            check_rust_skipped_tests(path, &lexed, &added_lines, violations);
            check_gpui_vertical_crush(path, &lexed, file_diff, &added_lines, violations);
            check_no_full_auto_or_allow_always(path, &lexed, &added_lines, violations);
            check_no_direct_ledger_write(path, &lexed, &added_lines, violations);
            check_provider_registry(path, &lexed, &added_lines, violations);
            check_gpui_direct_design_values(path, &lexed, &added_lines, violations);
        }
        Language::TsJs { .. } => {
            check_ts_skipped_tests(path, &lexed, &added_lines, violations);
            check_no_new_use_effect(path, &lexed, file_diff, &added_lines, violations);
            check_web_direct_spacing_values(path, &lexed, &added_lines, violations);
            check_web_ts_common_tokens(path, &lexed, &added_lines, violations);
        }
        Language::Kotlin => {
            check_kotlin_lint_suppression(path, &lexed, &added_lines, violations);
            check_kotlin_skipped_tests(path, &lexed, &added_lines, violations);
            check_android_direct_spacing_values(path, &lexed, &added_lines, violations);
            check_android_common_tokens(path, &lexed, &added_lines, violations);
        }
        Language::Swift => {
            check_swift_skipped_tests(path, &lexed, &added_lines, violations);
            check_ios_direct_spacing_values(path, &lexed, &added_lines, violations);
            check_ios_common_tokens(path, &lexed, &added_lines, violations);
        }
        Language::Python => {}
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

    lower.ends_with(".json")
        && (lower.starts_with("client_secret_")
            || lower.contains("auth")
            || lower.contains("credentials"))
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
            let items: Vec<&str> = args.split(',').filter(|a| !a.is_empty()).collect();
            if items.is_empty() {
                has_other = true;
            }
            for arg in items {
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
        let parts = split_top_level(cfg_args, b',');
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
            let parts = split_top_level(cfg_args, b',');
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

const TS_TEST_RUNNERS: [&str; 7] = [
    "it", "test", "describe", "suite", "bench", "context", "specify",
];

fn check_python_lint_suppression(
    path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let synth;
    let src = match content {
        Some(c) => c,
        None => {
            synth = file_diff.synthesize_content();
            &synth
        }
    };
    let lexed = lex_source(Language::Python, src);
    for comment in &lexed.comments {
        let Some(line_no) = first_added_in_span(comment.start_line, comment.end_line, added_lines)
        else {
            continue;
        };
        if crate::comments::is_comment_lint_suppression(Language::Python, &comment.content) {
            violations.push(Violation {
                rule: "ADR-0001-LINT-SUPPRESSION",
                path: path.to_string(),
                line: line_no,
                message: "Python lint/type suppression comment is forbidden".to_string(),
            });
        }
    }
}

const TS_TEST_CONTEXT_RECEIVERS: [&str; 3] = ["ctx", "t", "this"];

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
        if has_ts_skip_pattern(code, in_test_file)
            || (in_test_file && has_multiline_ts_test_option_skip(lexed, line_no, code))
        {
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
        if has_test_runner_member_pattern(code, pat, false) {
            return true;
        }
    }

    if in_test_file && has_test_runner_member_pattern(code, ".skip(", true) {
        return true;
    }

    for fn_name in ["xit", "xdescribe", "xtest", "fit", "fdescribe", "ftest"] {
        if contains_unqualified_word_call(code, fn_name) {
            return true;
        }
    }

    let is_test_call_line = TS_TEST_RUNNERS
        .iter()
        .any(|runner| contains_unqualified_word_call(code, runner));
    is_test_call_line && has_ts_option_skip_or_todo(code)
}

fn has_multiline_ts_test_option_skip(lexed: &LexedFile, line_no: usize, code: &str) -> bool {
    let has_skip_or_todo = has_object_prop_true(code, "skip")
        || has_object_prop_true(code, "todo")
        || has_object_prop_not_false(code, "skip");
    if !has_skip_or_todo {
        return false;
    }
    if code.contains('=') || has_non_test_runner_call(code) {
        return false;
    }
    let start = line_no.saturating_sub(6).max(1);
    for prev in (start..line_no).rev() {
        let Some(prev_view) = lexed.line_view(prev) else {
            continue;
        };
        let prev_code = &prev_view.code_no_strings;
        if prev_code.contains("=>")
            || prev_code.contains(';')
            || prev_code.contains('=')
            || contains_word(prev_code, "function")
            || has_non_test_runner_call(prev_code)
        {
            return false;
        }
        if TS_TEST_RUNNERS
            .iter()
            .any(|runner| contains_unqualified_word_call(prev_code, runner))
        {
            return true;
        }
    }
    false
}

fn has_non_test_runner_call(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'(' && i > 0 {
            let mut end = i;
            while end > 0 && bytes[end - 1].is_ascii_whitespace() {
                end -= 1;
            }
            let mut start = end;
            while start > 0
                && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
            {
                start -= 1;
            }
            if start < end {
                let ident = &code[start..end];
                if !TS_TEST_RUNNERS.contains(&ident)
                    && !matches!(
                        ident,
                        "if" | "for" | "while" | "switch" | "catch" | "return"
                    )
                {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn has_test_runner_member_pattern(code: &str, pat: &str, include_context_receivers: bool) -> bool {
    let mut offset = 0usize;
    while let Some(rel) = code[offset..].find(pat) {
        let dot_pos = offset + rel;
        if let Some(root) = find_member_chain_root(code, dot_pos) {
            let allowed = TS_TEST_RUNNERS.contains(&root)
                || (include_context_receivers && TS_TEST_CONTEXT_RECEIVERS.contains(&root));
            if allowed {
                return true;
            }
        }
        offset = dot_pos + 1;
    }
    false
}

fn find_member_chain_root(code: &str, dot_pos: usize) -> Option<&str> {
    let bytes = code.as_bytes();
    let mut cursor = dot_pos;

    loop {
        while cursor > 0 && bytes[cursor - 1].is_ascii_whitespace() {
            cursor -= 1;
        }
        let end = cursor;
        while cursor > 0 && (bytes[cursor - 1].is_ascii_alphanumeric() || bytes[cursor - 1] == b'_')
        {
            cursor -= 1;
        }
        if cursor == end {
            return None;
        }
        let root = &code[cursor..end];

        let mut before = cursor;
        while before > 0 && bytes[before - 1].is_ascii_whitespace() {
            before -= 1;
        }
        if before > 0 && bytes[before - 1] == b'.' {
            cursor = before - 1;
            continue;
        }
        return Some(root);
    }
}

fn contains_unqualified_word_call(haystack: &str, word: &str) -> bool {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return false;
    }
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let mut before = i;
            while before > 0 && h[before - 1].is_ascii_whitespace() {
                before -= 1;
            }
            let preceded_by_dot = before > 0 && h[before - 1] == b'.';
            let rest = haystack[i + w.len()..].trim_start();
            if !preceded_by_dot && rest.starts_with('(') {
                return true;
            }
        }
        i += 1;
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
        if annotations.iter().any(|name| name.starts_with("Suppress")) {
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
        if bytes.get(start) == Some(&b'[') {
            let end = collect_kotlin_bracket_annotations(code, start, &mut names);
            i = end.max(i + 1);
            continue;
        }
        let mut cursor = start;
        while cursor < bytes.len() {
            let b = bytes[cursor];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b':' {
                cursor += 1;
            } else {
                break;
            }
        }
        if bytes.get(cursor) == Some(&b'[') && bytes.get(cursor.saturating_sub(1)) == Some(&b':') {
            let end = collect_kotlin_bracket_annotations(code, cursor, &mut names);
            i = end.max(i + 1);
            continue;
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

fn collect_kotlin_bracket_annotations(
    code: &str,
    open_bracket: usize,
    names: &mut Vec<String>,
) -> usize {
    let bytes = code.as_bytes();
    let mut i = open_bracket + 1;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 1usize;

    while i < bytes.len() && bracket_depth > 0 {
        let b = bytes[i];
        match b {
            b'[' => {
                bracket_depth += 1;
                i += 1;
            }
            b']' => {
                bracket_depth -= 1;
                i += 1;
            }
            b'(' => {
                paren_depth += 1;
                i += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                i += 1;
            }
            c if paren_depth == 0
                && bracket_depth == 1
                && (c.is_ascii_alphabetic() || c == b'_') =>
            {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
                {
                    i += 1;
                }
                let raw = &code[start..i];
                let simple = raw.rsplit('.').next().unwrap_or(raw);
                if !simple.is_empty() {
                    names.push(simple.to_string());
                }
            }
            _ => i += 1,
        }
    }
    i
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
        if has_swift_skip_pattern(code, is_test_path(path)) {
            violations.push(Violation {
                rule: "ADR-0001-NO-SKIPPED-TESTS",
                path: path.to_string(),
                line: line_no,
                message: "Swift test skip or expected-failure trait is forbidden".to_string(),
            });
        }
    }
}

fn has_swift_skip_pattern(code: &str, is_test_file: bool) -> bool {
    if contains_word_prefix(code, "XCTSkip")
        || contains_word(code, "XCTExpectFailure")
        || contains_word(code, "withKnownIssue")
    {
        return true;
    }
    if !is_test_file {
        return false;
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
        for jsx in &lexed.jsx_texts {
            let Some(line_no) = first_added_in_span(jsx.start_line, jsx.end_line, added_lines)
            else {
                continue;
            };
            if reported_lines.contains(&line_no) {
                continue;
            }
            if let Some(term) = find_forbidden_ui_copy_term(&jsx.value) {
                reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: "ADR-0003-UI-COPY",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "raw internal term {term:?} is forbidden in user-facing UI text"
                    ),
                });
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
    if is_test_path(path) || is_external_ref_self_or_exempt_path(path) {
        return;
    }

    let is_ui_or_contract_str_target =
        is_external_ref_target_path(path) || path.starts_with("app/packages/contracts/src/");
    let is_code_ident_target =
        is_ui_or_contract_str_target || path.starts_with("server-rs/crates/");

    if !is_ui_or_contract_str_target && !is_code_ident_target {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    if is_ui_or_contract_str_target {
        for lit in &lexed.strings {
            let Some(line_no) = first_added_in_span(lit.start_line, lit.end_line, added_lines)
            else {
                continue;
            };
            if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
                continue;
            }
            if is_protocol_or_cookie_identifier(&lit.value) || is_env_lookup_line(lexed, line_no) {
                continue;
            }
            if let Some(brand) = find_external_ref_name(&lit.value)
                && !is_allowed_external_ref_for_path(path, brand)
            {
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
            for jsx in &lexed.jsx_texts {
                let Some(line_no) = first_added_in_span(jsx.start_line, jsx.end_line, added_lines)
                else {
                    continue;
                };
                if reported_lines.contains(&line_no) {
                    continue;
                }
                if let Some(brand) = find_external_ref_name(&jsx.value)
                    && !is_allowed_external_ref_for_path(path, brand)
                {
                    reported_lines.insert(line_no);
                    violations.push(Violation {
                        rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                        path: path.to_string(),
                        line: line_no,
                        message: format!(
                            "external reference product name {brand:?} is forbidden in UI text"
                        ),
                    });
                }
            }
        }
    }

    if is_code_ident_target {
        for &line_no in added_lines {
            if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
                continue;
            }
            let Some(view) = lexed.line_view(line_no) else {
                continue;
            };
            let cleaned = strip_legacy_ident_tokens(&view.code_no_strings);
            if let Some(brand) = find_external_ref_name_in_code(&cleaned)
                && !is_allowed_external_ref_for_path(path, brand)
            {
                reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "external reference product name {brand:?} is forbidden in identifiers"
                    ),
                });
            }
        }

        for comment in &lexed.comments {
            let Some(line_no) =
                first_added_in_span(comment.start_line, comment.end_line, added_lines)
            else {
                continue;
            };
            if lexed.is_line_in_test(line_no) || reported_lines.contains(&line_no) {
                continue;
            }
            if let Some(brand) = find_external_ref_name(&comment.content)
                && !is_allowed_external_ref_for_path(path, brand)
            {
                reported_lines.insert(line_no);
                violations.push(Violation {
                    rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                    path: path.to_string(),
                    line: line_no,
                    message: format!(
                        "external reference product name {brand:?} is forbidden in comments"
                    ),
                });
            }
        }
    }
}

fn check_document_external_ref_names(
    path: &str,
    file_diff: &FileDiff,
    violations: &mut Vec<Violation>,
) {
    if is_test_path(path)
        || path.contains("/node_modules/")
        || path.contains("/dist/")
        || path.contains("/target/")
    {
        return;
    }
    for (line_no, text) in file_diff.added_lines() {
        if let Some(brand) = find_external_ref_name(text) {
            violations.push(Violation {
                rule: "ADR-0008-NO-EXTERNAL-REF-NAMES",
                path: path.to_string(),
                line: line_no,
                message: format!(
                    "external reference product name {brand:?} is forbidden in UI documents and HTML artifacts"
                ),
            });
        }
    }
}

fn is_external_ref_self_or_exempt_path(path: &str) -> bool {
    path.starts_with("server-rs/crates/af-adr-lint/")
        || path.starts_with("server-rs/crates/af-redact/")
        || path == "server-rs/crates/af-desk-tools/src/third_party_notices.rs"
        || path == "app/apps/web/src/lib/i18n/messages/ko-settings.ts"
        || path == "app/apps/web/src/lib/i18n/messages/en-settings.ts"
}

fn is_allowed_external_ref_for_path(path: &str, brand: &str) -> bool {
    brand == "Hermes"
        && (path == "app/packages/contracts/src/p45-templates.ts"
            || path.starts_with("app/apps/server/src/bots/import/")
            || path == "server-rs/crates/af-skill-bundle/src/auto_resolve.rs")
}

fn strip_legacy_ident_tokens(code: &str) -> String {
    code.replace("CodeDenClient", " ")
        .replace("CODEDEN_", " ")
        .replace("codeden_", " ")
}

fn find_external_ref_name_in_code(code: &str) -> Option<&'static str> {
    let lower = code.to_ascii_lowercase();
    for (needle, label) in [
        ("codeden", "CodeDen"),
        ("openbot", "OpenBot"),
        ("opendesign", "OpenDesign"),
        ("orca", "Orca"),
        ("ego-browser", "ego-browser"),
        ("t3code", "t3code"),
        ("rakazo", "Rakazo"),
        ("hermes", "Hermes"),
        ("openclaw", "OpenClaw"),
        ("nanoclaw", "NanoClaw"),
        ("goose", "Goose"),
        ("paseo", "Paseo"),
    ] {
        if contains_brand_term(&lower, needle, false) {
            return Some(label);
        }
    }
    for word in split_ident_subwords(code) {
        let w_lower = word.to_ascii_lowercase();
        for (needle, label) in [
            ("codeden", "CodeDen"),
            ("openbot", "OpenBot"),
            ("opendesign", "OpenDesign"),
            ("orca", "Orca"),
            ("t3code", "t3code"),
            ("rakazo", "Rakazo"),
            ("hermes", "Hermes"),
            ("openclaw", "OpenClaw"),
            ("nanoclaw", "NanoClaw"),
            ("goose", "Goose"),
            ("paseo", "Paseo"),
        ] {
            if w_lower == needle {
                return Some(label);
            }
        }
    }
    None
}

fn split_ident_subwords(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                if bytes[i].is_ascii_uppercase() && bytes[i - 1].is_ascii_lowercase() {
                    break;
                }
                i += 1;
            }
            out.push(&code[start..i]);
        } else {
            i += 1;
        }
    }
    out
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
        ("rakazo", "Rakazo"),
        ("hermes", "Hermes"),
        ("openclaw", "OpenClaw"),
        ("nanoclaw", "NanoClaw"),
        ("goose", "Goose"),
        ("paseo", "Paseo"),
    ] {
        if contains_brand_term(&lower, needle, false) {
            return Some(label);
        }
    }
    ["Linear", "Cursor"]
        .into_iter()
        .find(|&label| contains_brand_term(text, label, true))
}

pub(crate) fn contains_brand_term(
    haystack: &str,
    needle: &str,
    reject_hyphen_or_colon: bool,
) -> bool {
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
    is_gpui && contains_word_brace(code_no_strings, "Rgba")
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
                if matches!(hex_len, 3 | 4 | 6 | 8) && next_ok {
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
    if !is_gpui_ui_crate_src_path(path) || is_test_path(path) {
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
    if !is_ledger_guarded_crate_src_path(path) || is_test_path(path) {
        return;
    }

    let ledger_lines: BTreeSet<usize> = lexed
        .strings
        .iter()
        .filter(|lit| lit.value.contains("ledger.jsonl"))
        .flat_map(|lit| lit.start_line..=lit.end_line)
        .filter(|&line_no| !lexed.is_line_in_test(line_no))
        .collect();

    let ledger_idents = collect_ledger_identifiers(lexed, &ledger_lines);

    if ledger_lines.is_empty() && ledger_idents.is_empty() {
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

        if has_direct_file_write_call(&view.code_no_strings) {
            let (stmt_start, stmt_end) = statement_line_bounds(lexed, line_no);
            let stmt_code = join_code_no_strings(lexed, stmt_start, stmt_end);
            if !is_readonly_open_options(&stmt_code)
                && (ledger_lines.range(stmt_start..=stmt_end).next().is_some()
                    || ledger_idents
                        .iter()
                        .any(|ident| contains_word(&stmt_code, ident)))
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
        }

        if ledger_lines.contains(&line_no) {
            let (stmt_start, stmt_end) = statement_line_bounds(lexed, line_no);
            let stmt_code = join_code_no_strings(lexed, stmt_start, stmt_end);
            let same_stmt_write =
                has_direct_file_write_call(&stmt_code) && !is_readonly_open_options(&stmt_code);
            let distant_write = extract_rust_binding_name(&view.code_no_strings)
                .is_some_and(|name| file_has_write_referencing_ident(lexed, name));
            if (same_stmt_write || distant_write) && reported.insert(line_no) {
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

fn statement_line_bounds(lexed: &LexedFile, target_line: usize) -> (usize, usize) {
    let min_line = target_line.saturating_sub(6).max(1);
    let max_line = (target_line + 6).min(lexed.lines.len());

    let mut start = target_line;
    while start > min_line {
        let prev = lexed
            .line_view(start - 1)
            .map(|v| v.code_no_strings.trim())
            .unwrap_or("");
        if prev.is_empty() || prev.ends_with(';') || prev.ends_with('{') || prev.ends_with('}') {
            break;
        }
        start -= 1;
    }

    let mut end = target_line;
    while end < max_line {
        let cur = lexed
            .line_view(end)
            .map(|v| v.code_no_strings.trim())
            .unwrap_or("");
        if cur.ends_with(';') || cur.ends_with('{') || cur.ends_with('}') {
            break;
        }
        end += 1;
    }

    (start, end)
}

fn join_code_no_strings(lexed: &LexedFile, start_line: usize, end_line: usize) -> String {
    let mut out = String::new();
    for ln in start_line..=end_line {
        if let Some(view) = lexed.line_view(ln) {
            out.push_str(&view.code_no_strings);
            out.push('\n');
        }
    }
    out
}

fn collect_ledger_identifiers(
    lexed: &LexedFile,
    ledger_lines: &BTreeSet<usize>,
) -> BTreeSet<String> {
    let mut bindings: Vec<(usize, usize, String)> = Vec::new();
    for line_no in 1..=lexed.lines.len() {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let Some(name) = extract_rust_binding_name(&view.code_no_strings) else {
            continue;
        };
        let mut end_line = line_no;
        while end_line < lexed.lines.len() && end_line < line_no + 6 {
            let cur = lexed
                .line_view(end_line)
                .map(|v| v.code_no_strings.as_str())
                .unwrap_or("");
            if cur.contains(';') {
                break;
            }
            end_line += 1;
        }
        bindings.push((line_no, end_line, name.to_string()));
    }

    let mut idents = BTreeSet::new();
    for (start_line, end_line, name) in &bindings {
        if ledger_lines.range(*start_line..=*end_line).next().is_some() {
            idents.insert(name.clone());
        }
    }

    for _ in 0..4 {
        let before = idents.len();
        for (start_line, end_line, name) in &bindings {
            if idents.contains(name) {
                continue;
            }
            let references_known = (*start_line..=*end_line).any(|ln| {
                lexed.line_view(ln).is_some_and(|v| {
                    let rhs = if ln == *start_line {
                        v.code_no_strings
                            .split_once('=')
                            .map(|(_, r)| r)
                            .unwrap_or("")
                    } else {
                        v.code_no_strings.as_str()
                    };
                    idents.iter().any(|ident| contains_word(rhs, ident))
                })
            });
            if references_known {
                idents.insert(name.clone());
            }
        }
        if idents.len() == before {
            break;
        }
    }

    idents
}

fn extract_rust_binding_name(line_code: &str) -> Option<&str> {
    let trimmed = line_code.trim_start();
    let mut rest = trimmed;
    if let Some(after_pub) = rest.strip_prefix("pub")
        && after_pub
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_whitespace() || b == b'(')
    {
        rest = after_pub.trim_start();
        if rest.starts_with('(')
            && let Some(close) = rest.find(')')
        {
            rest = rest[close + 1..].trim_start();
        }
    }

    let (is_let, after_kw) = if let Some(r) = strip_keyword(rest, "const") {
        (false, r)
    } else if let Some(r) = strip_keyword(rest, "static") {
        (false, strip_keyword(r, "mut").unwrap_or(r))
    } else {
        let r = strip_keyword(rest, "let")?;
        (true, strip_keyword(r, "mut").unwrap_or(r))
    };

    let bytes = after_kw.as_bytes();
    let &first = bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut end = 1usize;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    let name = &after_kw[..end];
    if name == "_" {
        return None;
    }
    if is_let && first.is_ascii_uppercase() {
        return unwrap_single_tuple_pattern_binding(&after_kw[end..]);
    }
    Some(name)
}

fn unwrap_single_tuple_pattern_binding(after_ctor: &str) -> Option<&str> {
    let rest = after_ctor.trim_start().strip_prefix('(')?;
    let close = rest.find(')')?;
    let mut inner = rest[..close].trim();
    if let Some(r) = strip_keyword(inner, "ref") {
        inner = r;
    }
    if let Some(r) = strip_keyword(inner, "mut") {
        inner = r;
    }
    let bytes = inner.as_bytes();
    let &first = bytes.first()?;
    if !first.is_ascii_lowercase() && first != b'_' {
        return None;
    }
    if bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        && inner != "_"
    {
        Some(inner)
    } else {
        None
    }
}

fn strip_keyword<'a>(input: &'a str, kw: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(kw)?;
    if rest.bytes().next().is_some_and(|b| b.is_ascii_whitespace()) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn file_has_write_referencing_ident(lexed: &LexedFile, ident: &str) -> bool {
    for line_no in 1..=lexed.lines.len() {
        if lexed.is_line_in_test(line_no) {
            continue;
        }
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        if has_direct_file_write_call(&view.code_no_strings) {
            let (stmt_start, stmt_end) = statement_line_bounds(lexed, line_no);
            let stmt_code = join_code_no_strings(lexed, stmt_start, stmt_end);
            if !is_readonly_open_options(&stmt_code) && contains_word(&stmt_code, ident) {
                return true;
            }
        }
    }
    false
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

fn check_no_new_use_effect(
    path: &str,
    lexed: &LexedFile,
    file_diff: &FileDiff,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    if !path.starts_with("app/apps/web/src/") || is_test_path(path) {
        return;
    }

    let mut removed_lines_buf = String::new();
    for hunk in &file_diff.hunks {
        for line in &hunk.lines {
            if let HunkLine::Removed { text } = line {
                removed_lines_buf.push_str(text);
                removed_lines_buf.push('\n');
            }
        }
    }
    let removed_calls = if removed_lines_buf.is_empty() {
        0
    } else {
        let removed_lexed = lex_source(lexed.language, &removed_lines_buf);
        count_word_calls(&removed_lexed.code_no_strings, "useEffect")
    };

    let mut added_call_lines: Vec<usize> = Vec::new();
    for &line_no in added_lines {
        let Some(view) = lexed.line_view(line_no) else {
            continue;
        };
        let count = count_word_calls(&view.code_no_strings, "useEffect");
        for _ in 0..count {
            added_call_lines.push(line_no);
        }
    }

    if added_call_lines.len() <= removed_calls {
        return;
    }

    let mut reported_lines = BTreeSet::new();
    for &line_no in added_call_lines.iter().skip(removed_calls) {
        if reported_lines.insert(line_no) {
            violations.push(Violation {
                rule: "ADR-0001-NO-NEW-USEEFFECT",
                path: path.to_string(),
                line: line_no,
                message: "new useEffect() calls are forbidden in app/apps/web/src/".to_string(),
            });
        }
    }
}

fn count_word_calls(haystack: &str, word: &str) -> usize {
    let h = haystack.as_bytes();
    let w = word.as_bytes();
    if w.is_empty() || h.len() < w.len() + 1 {
        return 0;
    }
    let mut count = 0usize;
    let mut i = 0usize;
    while i + w.len() <= h.len() {
        if &h[i..i + w.len()] == w && is_word_start(h, i) && is_word_end(h, i + w.len()) {
            let rest = haystack[i + w.len()..].trim_start();
            if rest.starts_with('(') {
                count += 1;
            }
        }
        i += 1;
    }
    count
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

fn is_ledger_guarded_crate_src_path(path: &str) -> bool {
    let rest = path
        .strip_prefix("server-rs/crates/")
        .or_else(|| path.strip_prefix("experiments/desk-gpui/crates/"));
    let Some(rest) = rest else {
        return false;
    };
    let Some((_, after_crate)) = rest.split_once('/') else {
        return false;
    };
    after_crate.starts_with("src/") && path.ends_with(".rs")
}

pub(crate) fn is_gpui_ui_crate_src_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("experiments/desk-gpui/crates/") else {
        return false;
    };
    let Some((crate_name, after_crate)) = rest.split_once('/') else {
        return false;
    };
    !crate_name.is_empty()
        && crate_name != "desk-protocol"
        && after_crate.starts_with("src/")
        && path.ends_with(".rs")
}

fn is_gpui_design_system_target(path: &str) -> bool {
    if !is_gpui_ui_crate_src_path(path) || is_test_path(path) {
        return false;
    }
    if path == "experiments/desk-gpui/crates/desk-gpui/src/theme.rs"
        || path == "experiments/desk-gpui/crates/desk-ui-kit/src/theme.rs"
        || path == "experiments/desk-gpui/crates/desk-gpui/src/generated_spacing.rs"
        || path == "experiments/desk-gpui/crates/desk-ui-kit/src/generated_spacing.rs"
        || path == "experiments/desk-gpui/crates/desk-gpui/src/generated_tokens.rs"
        || path == "experiments/desk-gpui/crates/desk-ui-kit/src/generated_tokens.rs"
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
        || path == "app/apps/web/src/styles/generated-spacing.css"
        || path == "app/apps/web/src/styles/generated-tokens.css"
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
    if is_gpui_ui_crate_src_path(path) {
        return !is_gpui_non_ui_host_file(path);
    }
    if path.starts_with("mobile/") {
        return !path.ends_with(".gradle.kts") && !path.ends_with(".gradle");
    }
    path.starts_with("app/apps/web/src/")
}

fn is_gpui_non_ui_host_file(path: &str) -> bool {
    matches!(
        path,
        "experiments/desk-gpui/crates/desk-gpui/src/cli.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/backend.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/bench.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/server_host.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/remote_attach.rs"
            | "experiments/desk-gpui/crates/desk-gpui/src/chat_transport.rs"
    )
}

fn is_android_strings_xml(path: &str) -> bool {
    path.starts_with("mobile/android/") && path.ends_with(".xml") && path.contains("/res/values")
}

pub(crate) fn is_test_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() > 1 {
        let dir_segments = &segments[..segments.len() - 1];
        for seg in dir_segments {
            if matches!(
                *seg,
                "tests" | "test" | "androidTest" | "__tests__" | "e2e" | "fixtures"
            ) {
                return true;
            }
            if path.starts_with("mobile/ios/") && seg.ends_with("Tests") {
                return true;
            }
        }
    }

    let file_name = segments.last().copied().unwrap_or("");
    if file_name.ends_with("_test.rs")
        || file_name.ends_with("_tests.rs")
        || file_name.ends_with("Test.kt")
        || file_name.ends_with("Tests.kt")
        || file_name.ends_with("Test.swift")
        || file_name.ends_with("Tests.swift")
    {
        return true;
    }

    for marker in [".test.", ".spec."] {
        if let Some((_, ext)) = file_name.rsplit_once(marker)
            && matches!(
                ext,
                "ts" | "tsx" | "js" | "jsx" | "mts" | "cts" | "mjs" | "cjs"
            )
        {
            return true;
        }
    }

    false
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

pub(crate) fn contains_word(haystack: &str, word: &str) -> bool {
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
