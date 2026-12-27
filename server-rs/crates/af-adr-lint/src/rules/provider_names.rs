use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::doc_refs::tracked_files;
use crate::Violation;
use crate::diff::{FileDiff, FileStatus, HunkLine};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::text::{AsciiNeedleSet, is_word_end, is_word_start, parallel_flat_map};

pub const PROVIDER_NAMES_RULE: &str = "provider-name-shrink-only";
pub const PROVIDER_NAMES_LIST: &str = "tools/provider-name-branch-pending.txt";
pub const PROVIDER_NAMES_RULE_SOURCE: &str =
    "server-rs/crates/af-adr-lint/src/rules/provider_names.rs";
pub const PROVIDER_REGISTRY_SOURCE: &str = "server-rs/crates/af-policy/src/providers.rs";

const ADAPTER_ROOT: &str = "server-rs/crates/af-desk-server/src/";
const PRODUCT_ROOTS: [&str; 4] = [
    "server-rs/crates/",
    "app/",
    "experiments/desk-gpui/",
    "mobile/",
];
const NON_PRODUCT_DIRS: [&str; 13] = [
    "tests",
    "test",
    "__tests__",
    "androidTest",
    "testFixtures",
    "testing",
    "UITests",
    "Tests",
    "e2e",
    "fixtures",
    "generated",
    "benches",
    "examples",
];
const REMEDY: &str =
    "ask the provider descriptor or the server flag instead of the provider name (ADR-0013 §2.8)";

/// Names of one registered provider, read from the registry source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredName {
    pub variant: String,
    pub id: String,
    pub aliases: Vec<String>,
}

/// Reads every `Variant => ProviderRegistration { id, aliases, .. }` row, including feature-gated ones.
pub fn registered_names(registry_source: &str) -> Vec<RegisteredName> {
    let lexed = lex_source(Language::Rust, registry_source);
    let mut names: Vec<RegisteredName> = Vec::new();
    let mut in_id = false;
    let mut in_aliases = false;
    for view in &lexed.line_views {
        if lexed.is_line_in_test(view.line_no) {
            continue;
        }
        let code = view.code_no_strings.trim();
        if let Some((variant, _)) = code.split_once("=> ProviderRegistration {") {
            in_id = false;
            in_aliases = false;
            names.push(RegisteredName {
                variant: variant.trim().to_string(),
                id: String::new(),
                aliases: Vec::new(),
            });
            continue;
        }
        let Some(current) = names.last_mut() else {
            continue;
        };
        let mut literals = lexed
            .strings
            .iter()
            .filter(|literal| literal.start_line == view.line_no)
            .map(|literal| literal.value.clone());
        if in_id {
            if let Some(id) = literals.next() {
                current.id = id;
                in_id = false;
            } else if code.contains(',') {
                in_id = false;
            }
            continue;
        }
        if in_aliases {
            current.aliases.extend(literals);
            if code.contains(']') {
                in_aliases = false;
            }
            continue;
        }
        if code.starts_with("id:") && current.id.is_empty() {
            if let Some(id) = literals.next() {
                current.id = id;
            } else {
                in_id = true;
            }
        } else if code.starts_with("aliases:") && current.aliases.is_empty() {
            current.aliases = literals.collect();
            if !code.contains(']') {
                in_aliases = true;
            }
        }
    }
    names.retain(|name| !name.id.is_empty());
    names
}

fn is_adapter(path: &str, names: &[RegisteredName]) -> bool {
    if path == PROVIDER_REGISTRY_SOURCE {
        return true;
    }
    let Some(rest) = path.strip_prefix(ADAPTER_ROOT) else {
        return false;
    };
    rest.split('/').any(|part| {
        let stem = part.strip_suffix(".rs").unwrap_or(part);
        names.iter().any(|name| {
            stem.strip_prefix(name.id.as_str())
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('_'))
        })
    })
}

fn is_product_code(path: &str) -> bool {
    if !PRODUCT_ROOTS.iter().any(|root| path.starts_with(root)) {
        return false;
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    let file = parts.pop().unwrap_or_default();
    let test_file = file.contains(".test.")
        || file.contains(".spec.")
        || file == "tests.rs"
        || file.ends_with("_tests.rs");
    !test_file
        && !parts
            .iter()
            .any(|dir| NON_PRODUCT_DIRS.contains(dir) || dir.ends_with("Tests"))
}

fn names_in_code(code: &str, language: Language, names: &[RegisteredName]) -> usize {
    let bytes = code.as_bytes();
    let mut count = 0usize;
    for name in names {
        if language == Language::Rust {
            count += code
                .match_indices(name.variant.as_str())
                .filter(|(at, _)| {
                    code[..*at].ends_with("::") && is_word_end(bytes, at + name.variant.len())
                })
                .count();
            continue;
        }
        let lower = code.to_ascii_lowercase();
        count += lower
            .match_indices(name.id.as_str())
            .filter(|(at, _)| {
                let end = at + name.id.len();
                let is_key = code[end..]
                    .trim_start_matches('?')
                    .trim_start()
                    .starts_with(':');
                is_word_start(bytes, *at)
                    && is_word_end(bytes, end)
                    && (code[..*at].ends_with('.') || is_key)
            })
            .count();
    }
    count
}

/// Counts provider names used as values in one source file, leaving out Rust test modules.
pub fn count_provider_names(
    language: Language,
    source: &str,
    names: &[RegisteredName],
) -> (usize, usize) {
    let lexed: LexedFile = lex_source(language, source);
    let mut count = 0usize;
    let mut first_line = 0usize;
    let mut add = |line: usize, hits: usize| {
        if hits > 0 {
            count += hits;
            first_line = if first_line == 0 {
                line
            } else {
                first_line.min(line)
            };
        }
    };
    for literal in &lexed.strings {
        let named = names
            .iter()
            .any(|name| name.id == literal.value || name.aliases.contains(&literal.value));
        if named && !lexed.is_line_in_test(literal.start_line) {
            add(literal.start_line, 1);
        }
    }
    for view in &lexed.line_views {
        if !lexed.is_line_in_test(view.line_no) {
            add(
                view.line_no,
                names_in_code(&view.code_no_strings, language, names),
            );
        }
    }
    (count, first_line)
}

/// Uses of a provider name found in one product file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderNameUse {
    pub count: usize,
    pub first_line: usize,
}

struct ProviderPrecheck {
    rust_strings: Vec<String>,
    rust_variants: Vec<String>,
    other_needles: AsciiNeedleSet,
}

impl ProviderPrecheck {
    fn new(names: &[RegisteredName]) -> Self {
        let mut rust_strings = Vec::new();
        let mut rust_variants = Vec::new();
        let mut raw_other = Vec::new();
        for name in names {
            rust_strings.push(name.id.clone());
            rust_variants.push(format!("::{}", name.variant));
            raw_other.push(name.id.as_bytes().to_vec());
            raw_other.push(name.variant.as_bytes().to_vec());
            for alias in &name.aliases {
                rust_strings.push(alias.clone());
                raw_other.push(alias.as_bytes().to_vec());
            }
        }
        Self {
            rust_strings,
            rust_variants,
            other_needles: AsciiNeedleSet::new(raw_other),
        }
    }

    fn matches(&self, language: Language, source: &str) -> bool {
        if language == Language::Rust {
            let has_variant = self
                .rust_variants
                .iter()
                .any(|variant| source.contains(variant.as_str()));
            if has_variant {
                return true;
            }
            let has_quote = source.contains('"');
            if !has_quote {
                return false;
            }
            return source.contains("\\x")
                || source.contains("\\u")
                || source.contains("\\\n")
                || source.contains("\\\r")
                || self
                    .rust_strings
                    .iter()
                    .any(|needle| source.contains(needle.as_str()));
        }
        self.other_needles.matches(source.as_bytes())
    }
}

pub fn collect_provider_name_uses(
    repo_root: &Path,
    tracked: &[String],
    names: &[RegisteredName],
) -> BTreeMap<String, ProviderNameUse> {
    let precheck = ProviderPrecheck::new(names);
    let candidates: Vec<(&String, Language)> = tracked
        .iter()
        .filter_map(|path| {
            let language = Language::from_path(path)?;
            (is_product_code(path) && !is_adapter(path, names)).then_some((path, language))
        })
        .collect();
    let entries = parallel_flat_map(&candidates, 16, |(path, language), out| {
        let Ok(source) = fs::read_to_string(repo_root.join(path)) else {
            return;
        };
        if !precheck.matches(*language, &source) {
            return;
        }
        let (count, first_line) = count_provider_names(*language, &source, names);
        if count > 0 {
            out.push(((*path).clone(), ProviderNameUse { count, first_line }));
        }
    });
    entries.into_iter().collect()
}

pub fn render_provider_names_pending(uses: &BTreeMap<String, ProviderNameUse>) -> String {
    uses.iter()
        .map(|(path, found)| format!("{path} {}\n", found.count))
        .collect()
}

fn list_violation(line: usize, message: String) -> Violation {
    Violation {
        rule: PROVIDER_NAMES_RULE,
        path: PROVIDER_NAMES_LIST.to_string(),
        line,
        message,
    }
}

fn parse_entry(raw: &str) -> Option<(&str, usize)> {
    let (path, count) = raw.trim().rsplit_once(' ')?;
    let count: usize = count.parse().ok()?;
    (count > 0 && !path.trim().is_empty()).then_some((path.trim(), count))
}

pub fn check_provider_names_state(
    uses: &BTreeMap<String, ProviderNameUse>,
    list: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(list_violation(
            1,
            "the provider name pending list is missing; lower its counts instead of deleting it (ADR-0013 §2.8)".to_string(),
        ));
        return;
    };
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, raw) in list.lines().enumerate() {
        let line = index + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let Some((path, count)) = parse_entry(raw) else {
            violations.push(list_violation(
                line,
                format!("malformed entry `{raw}`; expected `<path> <count>`"),
            ));
            continue;
        };
        if listed.insert(path, count).is_some() {
            violations.push(list_violation(line, format!("duplicate entry `{path}`")));
            continue;
        }
        let actual = uses.get(path).map_or(0, |found| found.count);
        if actual < count {
            violations.push(list_violation(
                line,
                format!(
                    "`{path}` now uses provider names {actual} times, not {count}; lower or remove this line so the list shrinks (ADR-0013 §2.8)"
                ),
            ));
        }
    }
    for (path, found) in uses {
        let allowed = listed.get(path.as_str()).copied().unwrap_or(0);
        if found.count > allowed {
            violations.push(Violation {
                rule: PROVIDER_NAMES_RULE,
                path: path.clone(),
                line: found.first_line,
                message: format!(
                    "provider names used {} times outside an adapter, {allowed} allowed; {REMEDY}. {PROVIDER_NAMES_LIST} may only shrink",
                    found.count
                ),
            });
        }
    }
}

pub(crate) fn scan_provider_names_with_tracked(
    repo_root: &Path,
    tracked: &[String],
) -> Result<BTreeMap<String, ProviderNameUse>, String> {
    let registry = fs::read_to_string(repo_root.join(PROVIDER_REGISTRY_SOURCE))
        .map_err(|err| format!("could not read {PROVIDER_REGISTRY_SOURCE}: {err}"))?;
    let names = registered_names(&registry);
    if names.is_empty() {
        return Err(format!(
            "no registered provider found in {PROVIDER_REGISTRY_SOURCE}"
        ));
    }
    Ok(collect_provider_name_uses(repo_root, tracked, &names))
}

pub fn scan_provider_names(repo_root: &Path) -> Result<BTreeMap<String, ProviderNameUse>, String> {
    scan_provider_names_with_tracked(repo_root, &tracked_files(repo_root)?)
}

pub(crate) fn check_provider_names_repo_with_tracked(
    repo_root: &Path,
    tracked: &[String],
    violations: &mut Vec<Violation>,
) {
    let list_path = repo_root.join(PROVIDER_NAMES_LIST);
    if !list_path.exists() && !repo_root.join(PROVIDER_NAMES_RULE_SOURCE).exists() {
        return;
    }
    match scan_provider_names_with_tracked(repo_root, tracked) {
        Ok(uses) => {
            let list = fs::read_to_string(&list_path).ok();
            check_provider_names_state(&uses, list.as_deref(), violations);
        }
        Err(message) => violations.push(list_violation(1, message)),
    }
}

pub fn check_provider_names_repo(repo_root: &Path, violations: &mut Vec<Violation>) {
    let list_path = repo_root.join(PROVIDER_NAMES_LIST);
    if !list_path.exists() && !repo_root.join(PROVIDER_NAMES_RULE_SOURCE).exists() {
        return;
    }
    match scan_provider_names(repo_root) {
        Ok(uses) => {
            let list = fs::read_to_string(&list_path).ok();
            check_provider_names_state(&uses, list.as_deref(), violations);
        }
        Err(message) => violations.push(list_violation(1, message)),
    }
}

fn removed_entries(file_diff: &FileDiff) -> BTreeMap<&str, usize> {
    file_diff
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter_map(|line| match line {
            HunkLine::Removed { text } => parse_entry(text),
            _ => None,
        })
        .collect()
}

fn path_before_rename<'a>(file_diffs: &'a [FileDiff], path: &'a str) -> &'a str {
    file_diffs
        .iter()
        .filter(|diff| diff.status == FileStatus::Renamed)
        .find(|diff| diff.new_path.as_deref() == Some(path))
        .and_then(|diff| diff.old_path.as_deref())
        .unwrap_or(path)
}

pub fn check_provider_names_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = file_diffs.iter().any(|diff| {
        diff.status == FileStatus::Added
            && diff.new_path.as_deref() == Some(PROVIDER_NAMES_RULE_SOURCE)
    });
    for file_diff in file_diffs.iter().filter(|diff| {
        [&diff.old_path, &diff.new_path]
            .into_iter()
            .any(|path| path.as_deref() == Some(PROVIDER_NAMES_LIST))
    }) {
        if file_diff.is_binary
            || matches!(file_diff.status, FileStatus::Deleted | FileStatus::Renamed)
            || (file_diff.status == FileStatus::Added && !bootstrap)
        {
            violations.push(list_violation(
                1,
                format!(
                    "the provider name pending list may only be edited as text to lower or remove lines; it may not be deleted, renamed, replaced by a binary, or created without {PROVIDER_NAMES_RULE_SOURCE} (ADR-0013 §2.8)"
                ),
            ));
            continue;
        }
        if file_diff.status != FileStatus::Modified {
            continue;
        }
        let removed = removed_entries(file_diff);
        for (line, text) in file_diff.added_lines() {
            let shrinks = parse_entry(text).is_some_and(|(path, count)| {
                let before = path_before_rename(file_diffs, path);
                let limit = removed.get(before).copied().unwrap_or(0);
                count < limit || (before != path && count == limit)
            });
            if !shrinks {
                violations.push(list_violation(
                    line,
                    format!("added line `{text}` grows the provider name pending list; {REMEDY}"),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PROVIDER_NAMES_LIST, PROVIDER_NAMES_RULE, PROVIDER_NAMES_RULE_SOURCE, count_provider_names,
        is_adapter, is_product_code, registered_names,
    };
    use crate::lexer::Language;
    use crate::lint_diff_text;

    const REGISTRY: &str = "provider_registry! {\n    Foo => ProviderRegistration {\n        id: \"foo\",\n        aliases: &[\"foo-code\"],\n    },\n    #[cfg(feature = \"x\")]\n    Bar => ProviderRegistration {\n        id: \"bar\",\n        aliases: &[],\n    },\n}\nconst OLD: &[Retired] = &[];\n";

    fn count(language: Language, source: &str) -> usize {
        count_provider_names(language, source, &registered_names(REGISTRY)).0
    }

    fn rule_hits(diff: &str) -> usize {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == PROVIDER_NAMES_RULE)
            .count()
    }

    fn list_diff(body: &str) -> String {
        format!(
            "diff --git a/{PROVIDER_NAMES_LIST} b/{PROVIDER_NAMES_LIST}\nindex 1111111..2222222 100644\n--- a/{PROVIDER_NAMES_LIST}\n+++ b/{PROVIDER_NAMES_LIST}\n{body}"
        )
    }

    #[test]
    fn registry_rows_give_ids_aliases_and_variants() {
        let names = registered_names(REGISTRY);
        let ids: Vec<&str> = names.iter().map(|name| name.id.as_str()).collect();
        assert_eq!(ids, ["foo", "bar"]);
        assert_eq!(names[0].aliases, ["foo-code"]);
        assert_eq!(names[1].variant, "Bar");
    }

    #[test]
    fn multiline_aliases_and_precheck_cover_aliases_and_variants() {
        let multiline = "provider_registry! {\n    AgyVariant => ProviderRegistration {\n        id:\n            \"agy\",\n        aliases: &[\n            \"antigravity\",\n            \"agy-legacy\",\n        ],\n    },\n}\n";
        let names = registered_names(multiline);
        assert_eq!(names.len(), 1);
        assert_eq!(names[0].variant, "AgyVariant");
        assert_eq!(names[0].id, "agy");
        assert_eq!(names[0].aliases, ["antigravity", "agy-legacy"]);
        let precheck = super::ProviderPrecheck::new(&names);
        assert!(precheck.matches(Language::Rust, "const s = \"antigravity\";"));
        assert!(precheck.matches(Language::Rust, "fn f(p: P) -> bool { p == P::AgyVariant }"));
        assert!(!precheck.matches(Language::Rust, "fn f() -> bool { true }"));
    }

    #[test]
    fn counts_names_as_values_in_every_client_language() {
        assert_eq!(
            count(
                Language::Rust,
                "fn f(p: P) -> bool { p == P::Foo || id == \"foo-code\" }\n"
            ),
            2
        );
        let ts = Language::TsJs { is_jsx: false };
        assert_eq!(
            count(ts, "const c = { foo: 1, bar: 2 }; if (id === 'foo') {}\n"),
            3
        );
        assert_eq!(count(Language::Swift, "switch p { case .foo: break }\n"), 1);
        assert_eq!(count(Language::Kotlin, "if (p == Kind.FOO) {}\n"), 1);
    }

    #[test]
    fn ignores_prose_longer_words_and_rust_test_modules() {
        assert_eq!(
            count(
                Language::Rust,
                "fn f() { log(\"use foo now\"); P::Food; }\n#[cfg(test)]\nmod tests {\n    fn t() { x(\"foo\"); }\n}\n"
            ),
            0
        );
    }

    #[test]
    fn adapters_and_tests_are_out_of_scope_and_shared_provider_code_is_in_scope() {
        let names = registered_names(REGISTRY);
        for path in [
            "server-rs/crates/af-desk-server/src/providers/foo.rs",
            "server-rs/crates/af-desk-server/src/providers/foo_auth.rs",
            "server-rs/crates/af-desk-server/src/foo_acp/plan.rs",
        ] {
            assert!(is_adapter(path, &names), "{path}");
        }
        for path in [
            "server-rs/crates/af-desk-server/src/providers/mod.rs",
            "server-rs/crates/af-desk-server/src/food.rs",
            "app/apps/web/src/foo.ts",
        ] {
            assert!(!is_adapter(path, &names) && is_product_code(path), "{path}");
        }
        for path in [
            "app/apps/web/src/a.test.ts",
            "server-rs/crates/x/tests/a.rs",
            "mobile/ios/Packages/Core/Tests/CoreTests/A.swift",
            "tools/a.mjs",
        ] {
            assert!(!is_product_code(path), "{path}");
        }
    }

    #[test]
    fn a_listed_count_may_fall_but_never_rise_or_appear() {
        for (body, violations) in [
            ("@@ -1,1 +1,1 @@\n-a.rs 3\n+a.rs 2\n", 0),
            ("@@ -1,2 +1,1 @@\n b.rs 1\n-a.rs 3\n", 0),
            ("@@ -1,1 +1,1 @@\n-a.rs 3\n+a.rs 4\n", 1),
            ("@@ -1,1 +1,1 @@\n-a.rs 3\n+b.rs 1\n", 1),
            ("@@ -1,1 +1,2 @@\n a.rs 3\n+b.rs 1\n", 1),
        ] {
            assert_eq!(rule_hits(&list_diff(body)), violations, "{body}");
        }
    }

    #[test]
    fn a_moved_file_keeps_its_count() {
        let moved =
            "diff --git a/a.rs b/b.rs\nsimilarity index 100%\nrename from a.rs\nrename to b.rs\n";
        let same = list_diff("@@ -1,1 +1,1 @@\n-a.rs 3\n+b.rs 3\n");
        let more = list_diff("@@ -1,1 +1,1 @@\n-a.rs 3\n+b.rs 4\n");
        assert_eq!(rule_hits(&format!("{moved}{same}")), 0);
        assert_eq!(rule_hits(&format!("{moved}{more}")), 1);
    }

    #[test]
    fn the_list_is_created_once_and_never_deleted_renamed_or_made_binary() {
        let created = |path: &str| {
            format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,1 @@\n+a.rs 1\n"
            )
        };
        assert_eq!(rule_hits(&created(PROVIDER_NAMES_LIST)), 1);
        assert_eq!(
            rule_hits(&(created(PROVIDER_NAMES_RULE_SOURCE) + &created(PROVIDER_NAMES_LIST))),
            0
        );
        for diff in [
            format!(
                "diff --git a/{PROVIDER_NAMES_LIST} b/{PROVIDER_NAMES_LIST}\ndeleted file mode 100644\n--- a/{PROVIDER_NAMES_LIST}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-a.rs 1\n"
            ),
            format!(
                "diff --git a/{PROVIDER_NAMES_LIST} b/o.txt\nsimilarity index 100%\nrename from {PROVIDER_NAMES_LIST}\nrename to o.txt\n"
            ),
            format!(
                "diff --git a/{PROVIDER_NAMES_LIST} b/{PROVIDER_NAMES_LIST}\nindex 1111111..2222222 100644\nBinary files a/{PROVIDER_NAMES_LIST} and b/{PROVIDER_NAMES_LIST} differ\n"
            ),
        ] {
            assert_eq!(rule_hits(&diff), 1, "{diff}");
        }
    }
}
