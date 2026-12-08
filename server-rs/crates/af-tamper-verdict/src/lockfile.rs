use super::JsNumber;
use super::diff::{DiffFile, HunkKind};
use super::jsre;
use super::jstext::{
    basename_of, decode_uri_component, dirname_of, index_of_after_first_char, trim, trim_end,
};
use super::manifest::Finding;
use super::patterns::{js_re, js_rei};
use std::collections::{BTreeSet, HashMap};
use url::Url;

pub const MANIFEST_TO_LOCKFILES: &[(&str, &[&str])] = &[
    (
        "package.json",
        &[
            "pnpm-lock.yaml",
            "package-lock.json",
            "npm-shrinkwrap.json",
            "yarn.lock",
            "bun.lock",
            "bun.lockb",
        ],
    ),
    ("Cargo.toml", &["Cargo.lock"]),
    ("pyproject.toml", &["uv.lock", "poetry.lock"]),
];

const LOCKFILE_TO_MANIFEST: &[(&str, &str)] = &[
    ("pnpm-lock.yaml", "package.json"),
    ("package-lock.json", "package.json"),
    ("npm-shrinkwrap.json", "package.json"),
    ("yarn.lock", "package.json"),
    ("bun.lock", "package.json"),
    ("bun.lockb", "package.json"),
    ("Cargo.lock", "Cargo.toml"),
    ("uv.lock", "pyproject.toml"),
    ("poetry.lock", "pyproject.toml"),
];

const ALLOWED_LOCKFILE_HOSTS: &[&str] = &[
    "registry.npmjs.org",
    "registry.yarnpkg.com",
    "crates.io",
    "static.crates.io",
    "index.crates.io",
    "pypi.org",
    "files.pythonhosted.org",
];

const SAFE_PROTOCOLS: &[&str] = &["npm", "workspace"];

js_re!(
    CARGO_OFFICIAL_INDEX_QUOTED_RE,
    r##""registry\+https:\/\/github\.com\/rust-lang\/crates\.io-index""##
);
js_re!(
    JSON_UNICODE_ESCAPE_RE,
    r##"\\u[0-9a-fA-F]{4}|\\u\{[0-9a-fA-F]+\}|\\x[0-9a-fA-F]{2}"##
);
js_re!(TRAILING_BACKSLASH_RE, r##"\\\s*$"##);
js_re!(JSON_LEADING_COLON_RE, r##"^\s*:"##);
js_re!(JSON_KEY_COLON_EOL_RE, r##"^\s*"[^"]+"\s*:\s*$"##);
js_re!(JSON_BARE_QUOTED_KEY_RE, r##"^\s*"[^"]*"\s*$"##);
js_rei!(
    LOCKFILE_ANY_SCHEME_URI_RE,
    r##"([A-Za-z][A-Za-z0-9+.-]*):\/\/[^\s"'<>),}]+"##
);
js_rei!(
    LOCKFILE_AT_PROTOCOL_RE,
    r##"@([A-Za-z][A-Za-z0-9+.-]*):([^\s"',}]+)"##
);
js_rei!(
    LOCKFILE_LOCATION_FIELD_RE,
    r##"\b(?:resolved|tarball|url|download|source)["']?\s*(?:[:=]\s*|\s+)["']([^"']+)["']|\b(?:resolved|tarball|url|download|source)\s*[:=]\s*([^\s"',{}]+)"##
);
js_rei!(
    LOCKFILE_VERSION_FIELD_RE,
    r##"\b(?:version|specifier)["']?\s*[:=]\s*["']?([A-Za-z][A-Za-z0-9+.-]*:[^\s"',}]+)"##
);
js_re!(
    LOCKFILE_PNPM_VERSION_LINE_RE,
    r##"^\s*["']?version["']?\s*:"##
);
js_re!(
    LOCKFILE_PNPM_VALID_VERSION_RE,
    r##"^\s*["']?version["']?\s*:\s*["']?(?:\d+\.[^"'\s]*|workspace:[^"'\s]*)["']?\s*$"##
);
js_re!(
    LOCKFILE_YAML_SMUGGLE_RE,
    r##"(?:^|[\s:,[{])![A-Za-z0-9_!-]+|(?:^|[\s:,[{])[&*][A-Za-z0-9_.-]+|:\s*[>|][+-]?\s*$|^\s*\?\s+"##
);
js_rei!(
    LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE,
    r##":\s*["']?(?:link|file|portal|exec|patch|git\+https?|git\+ssh|git|ssh|ftp):"##
);
js_re!(
    LOCKFILE_YAML_FLOW_HEADER_RE,
    r##"^\s{0,4}['"]?[^:'"\n]+@[^:'"\n]+['"]?\s*:\s*\{"##
);
js_rei!(
    LOCKFILE_PNPM_FLOW_VER_RE,
    r##"\{[^}]*\b(?:version|specifier)\s*:"##
);
js_re!(
    LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE,
    r##"^\s*['"]?(?!resolution['"]?\s*:)([^:'"\s]+)['"]?\s*:\s*['"]?(?:(?:npm:)?(\/?@?[A-Za-z][A-Za-z0-9_./-]*)@[^\s'",}]+|\/(@?[A-Za-z][A-Za-z0-9_.-]*(?:\/[A-Za-z0-9_.-]+)?)\/\d+[^\s'",}]*)"##
);
js_rei!(
    LOCKFILE_SPLIT_KEY_RE,
    r##"^\s*["']?(?:resolved|resolution|tarball|url|download|source|version|specifier|link|repo|type|directory|path|editable|virtual)["']?\s*[:=]\s*$"##
);
js_rei!(
    LOCKFILE_BARE_SCHEME_LINE_RE,
    r##"^\s*["']?(?:link|file|portal|patch|exec|git\+https?|git\+ssh|git|ssh):"##
);
js_rei!(
    LOCKFILE_STRUCTURAL_BLOCK_RE,
    r##"\blink["']?\s*[:=]\s*true\b|\brepo["']?\s*[:=]\s*[^\s,}]+|\btype["']?\s*[:=]\s*["']?(?:git|directory|file|path|editable)["']?|\b(?:directory|editable|virtual)["']?\s*[:=]\s*["']?(?!\.(?:["']|\s|,|\}|$))[^\s,}]+|\{\s*[^}]*\b(?:directory|path|editable)["']?\s*[:=]"##
);
js_rei!(GIT_AT_RE, r##"\bgit@[^\s"',}]+"##);
js_rei!(
    YARN_BUILTIN_COMPAT_PATCH_RE,
    r##"^(typescript|resolve|fsevents)@[^#\s]+#(?:~|optional!)?builtin<compat\/\1>(?:::[^"'\s]*)?$"##
);
js_rei!(
    YARN_BERRY_RES_RE,
    r##"^\s*resolution\s*:\s*["']([^"']+)["']"##
);
js_rei!(YARN_NPM_ALIAS_RE, r##"@npm:"##);
js_rei!(YARN_AFTER_PKG_NPM_ALIAS_RE, r##"^npm:[^@\s]+@"##);
js_re!(YARN_HEADER_START_RE, r##"^[^\s#]"##);
js_re!(
    NPM_NODE_MODULES_OPEN_RE,
    r##""([^"]*node_modules\/([^"]+))"\s*:\s*\{"##
);
js_re!(NPM_NAME_FIELD_RE, r##""name"\s*:\s*"([^"]+)""##);
js_re!(
    PNPM_PKG_HEADER_RE,
    r##"^\s{1,4}['"]?(\/?@?[A-Za-z0-9_.-]+(?:\/[A-Za-z0-9_.-]+)?@[^:'"\s]+)['"]?\s*:\s*$"##
);
js_re!(BUN_ARRAY_OPEN_RE, r##"^\s*"([^"]+)"\s*:\s*\[(.*)$"##);
js_re!(BUN_FIRST_STRING_RE, r##"^\s*"([^"]+)""##);
js_re!(BUN_ENTRY_RE, r##""[^"]+"\s*:\s*\["##);

fn has_yaml_inline_comment(line: &str) -> bool {
    let mut quote: Option<char> = None;
    let mut prev: Option<char> = None;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if q == '"' && ch == '\\' {
                if let Some(escaped) = chars.next() {
                    prev = Some(escaped);
                    continue;
                }
            } else if ch == q {
                quote = None;
            }
            prev = Some(ch);
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch == '#' && matches!(prev, Some(' ') | Some('\t')) {
            return true;
        }
        prev = Some(ch);
    }
    false
}

pub fn has_unclosed_quote(line: &str, check_single: bool) -> bool {
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            if q == '"' && ch == '\\' && chars.peek().is_some() {
                chars.next();
                continue;
            }
            if q == '\'' && ch == '\'' && chars.peek() == Some(&'\'') {
                chars.next();
                continue;
            }
            if ch == q {
                quote = None;
            }
            continue;
        }
        if ch == '"' {
            quote = Some('"');
        } else if check_single && ch == '\'' {
            quote = Some('\'');
        }
    }
    quote.is_some()
}

fn has_jsonc_comment_outside_strings(line: &str) -> bool {
    let mut in_str = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_str {
            if ch == '\\' && chars.peek().is_some() {
                chars.next();
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        if ch == '"' {
            in_str = true;
        } else if ch == '/' && matches!(chars.peek(), Some('/') | Some('*')) {
            return true;
        }
    }
    false
}

pub fn is_disallowed_json_structure_line(line: &str) -> Option<&'static str> {
    if JSON_UNICODE_ESCAPE_RE.is_match(line) {
        return Some("Encoded escape sequence");
    }
    if line.contains("\\/") {
        return Some("Escaped slash sequence");
    }
    if TRAILING_BACKSLASH_RE.is_match(line) {
        return Some("Trailing backslash line continuation");
    }
    if has_unclosed_quote(line, false) {
        return Some("Unclosed JSON string across line boundary");
    }
    if has_jsonc_comment_outside_strings(line) {
        return Some("JSONC comment smuggling");
    }
    if JSON_LEADING_COLON_RE.is_match(line) {
        return Some("Split JSON member starting with ':'");
    }
    if JSON_KEY_COLON_EOL_RE.is_match(line) {
        return Some("Split JSON key-without-value line");
    }
    if JSON_BARE_QUOTED_KEY_RE.is_match(line) {
        return Some("Bare JSON string key without ':' on same line");
    }
    None
}

pub fn is_tracked_lockfile(path: &str) -> bool {
    let base = basename_of(path);
    LOCKFILE_TO_MANIFEST.iter().any(|(lock, _)| *lock == base)
}

fn lockfiles_for(manifest_base: &str) -> Option<&'static [&'static str]> {
    MANIFEST_TO_LOCKFILES
        .iter()
        .find(|(name, _)| *name == manifest_base)
        .map(|(_, locks)| *locks)
}

pub fn expected_lockfile_label(manifest_path: &str) -> &'static str {
    lockfiles_for(basename_of(manifest_path))
        .and_then(|locks| locks.first().copied())
        .unwrap_or("lockfile")
}

pub fn has_matching_updated_lockfile(manifest_path: &str, updated: &BTreeSet<String>) -> bool {
    let Some(expected) = lockfiles_for(basename_of(manifest_path)) else {
        return true;
    };
    let mut dir = dirname_of(manifest_path);
    loop {
        for lock_name in expected {
            let candidate = if dir.is_empty() {
                (*lock_name).to_string()
            } else {
                format!("{dir}/{lock_name}")
            };
            if updated.contains(&candidate) {
                return true;
            }
        }
        if dir.is_empty() {
            break;
        }
        dir = dirname_of(dir);
    }
    false
}

pub struct ManifestIndex<'a> {
    by_name: HashMap<&'static str, BTreeSet<&'a str>>,
}

impl<'a> ManifestIndex<'a> {
    pub fn new(manifests: &'a BTreeSet<String>) -> ManifestIndex<'a> {
        let mut by_name: HashMap<&'static str, BTreeSet<&'a str>> = HashMap::new();
        for manifest in manifests {
            let base = basename_of(manifest);
            if let Some((_, name)) = LOCKFILE_TO_MANIFEST.iter().find(|(_, name)| *name == base) {
                by_name.entry(name).or_default().insert(manifest.as_str());
            }
        }
        ManifestIndex { by_name }
    }
}

pub fn has_matching_changed_manifest(lockfile_path: &str, index: &ManifestIndex<'_>) -> bool {
    let base = basename_of(lockfile_path);
    let Some((_, expected_manifest)) = LOCKFILE_TO_MANIFEST.iter().find(|(lock, _)| *lock == base)
    else {
        return true;
    };
    let Some(set) = index.by_name.get(expected_manifest) else {
        return false;
    };
    let lock_dir = dirname_of(lockfile_path);
    let mut sibling = String::with_capacity(lock_dir.len() + expected_manifest.len() + 1);
    sibling.push_str(lock_dir);
    if !lock_dir.is_empty() {
        sibling.push('/');
    }
    sibling.push_str(expected_manifest);
    if set.contains(sibling.as_str()) {
        return true;
    }
    if *expected_manifest != "Cargo.toml" && *expected_manifest != "package.json" {
        return false;
    }
    if lock_dir.is_empty() {
        return true;
    }
    sibling.clear();
    sibling.push_str(lock_dir);
    sibling.push('/');
    set.range::<str, _>((
        std::ops::Bound::Included(sibling.as_str()),
        std::ops::Bound::Unbounded,
    ))
    .next()
    .is_some_and(|first| first.starts_with(sibling.as_str()))
}

fn count_brace_delta(line: &str) -> i64 {
    let mut delta = 0;
    let mut in_str = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_str {
            if ch == '\\' && chars.peek().is_some() {
                chars.next();
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn strip_pkg_version_suffix(spec: &str) -> Option<&str> {
    let cleaned = trim(spec)
        .trim_start_matches(['\'', '"', '/'])
        .trim_end_matches(['\'', '"', ':']);
    let at = index_of_after_first_char(cleaned, '@')?;
    Some(&cleaned[..at])
}

fn strip_one_quote_each_side(text: &str) -> &str {
    let text = text.strip_prefix(['\'', '"']).unwrap_or(text);
    text.strip_suffix(['\'', '"']).unwrap_or(text)
}

fn slice_from_utf16_offset(text: &str, units: usize) -> Option<&str> {
    let mut seen = 0;
    for (byte, c) in text.char_indices() {
        if seen == units {
            return Some(&text[byte..]);
        }
        seen += c.len_utf16();
        if seen > units {
            return None;
        }
    }
    Some("")
}

struct YarnHeader {
    pkg: Option<String>,
    mixed_or_aliased: bool,
}

fn parse_yarn_header_descriptors(line: &str) -> YarnHeader {
    let trimmed = trim(line);
    let without_colon = trimmed.strip_suffix(':').unwrap_or(trimmed);
    let without_colon = strip_one_quote_each_side(without_colon);
    let parts: Vec<&str> = without_colon
        .split(',')
        .map(trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return YarnHeader {
            pkg: None,
            mixed_or_aliased: false,
        };
    }
    let mut first_pkg: Option<&str> = None;
    for part in parts {
        let cleaned = strip_one_quote_each_side(part);
        let Some(pkg) = strip_pkg_version_suffix(cleaned) else {
            return YarnHeader {
                pkg: None,
                mixed_or_aliased: true,
            };
        };
        let pkg_units = pkg.encode_utf16().count();
        let after_pkg = slice_from_utf16_offset(cleaned, pkg_units + 1).unwrap_or("");
        if YARN_AFTER_PKG_NPM_ALIAS_RE.is_match(after_pkg) {
            return YarnHeader {
                pkg: None,
                mixed_or_aliased: true,
            };
        }
        match first_pkg {
            None => first_pkg = Some(pkg),
            Some(first) if first != pkg => {
                return YarnHeader {
                    pkg: None,
                    mixed_or_aliased: true,
                };
            }
            Some(_) => {}
        }
    }
    YarnHeader {
        pkg: first_pkg.map(str::to_string),
        mixed_or_aliased: false,
    }
}

fn extract_bun_expected_pkg(key: &str) -> String {
    if let Some(idx) = key.rfind("/@") {
        return key[idx + 1..].to_string();
    }
    if key.starts_with('@') {
        return key.to_string();
    }
    match key.rfind('/') {
        Some(idx) => key[idx + 1..].to_string(),
        None => key.to_string(),
    }
}

fn extract_npm_tarball_package(parsed: &Url) -> Result<Option<String>, ()> {
    let host = parsed.host_str().unwrap_or("").to_lowercase();
    if host != "registry.npmjs.org" && host != "registry.yarnpkg.com" {
        return Ok(None);
    }
    let path = parsed.path();
    let Some(idx) = path.find("/-/") else {
        return Ok(None);
    };
    if idx <= 1 {
        return Ok(None);
    }
    decode_uri_component(&path[1..idx]).map(Some).ok_or(())
}

fn is_allowed_lockfile_https_url(
    raw_value: &str,
    expected_pkg: Option<&str>,
    require_pkg_header: bool,
) -> Result<(), String> {
    let trimmed = trim(raw_value);
    let normalized = trimmed
        .strip_prefix("registry+")
        .filter(|rest| rest.starts_with("https://"))
        .unwrap_or(trimmed);
    if !normalized.starts_with("https://") {
        return Err(format!(
            "Lockfile source '{trimmed}' is not an allowlisted HTTPS registry URL"
        ));
    }
    let malformed = || format!("Malformed dependency URL '{trimmed}' in lockfile");
    let parsed = Url::parse(normalized).map_err(|_| malformed())?;
    let hostname = parsed.host_str().unwrap_or("");
    if !ALLOWED_LOCKFILE_HOSTS.contains(&hostname.to_lowercase().as_str()) {
        return Err(format!(
            "Lockfile URL host '{hostname}' is outside the allowed registry allowlist"
        ));
    }
    let tarball_pkg = extract_npm_tarball_package(&parsed).map_err(|_| malformed())?;
    if let Some(tarball) = tarball_pkg
        && require_pkg_header
    {
        let Some(expected) = expected_pkg else {
            return Err(format!(
                "Lockfile tarball URL for '{tarball}' modified without enclosing package header in diff context"
            ));
        };
        if tarball != expected {
            return Err(format!(
                "Lockfile tarball package '{tarball}' does not match entry '{expected}'"
            ));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LockKind {
    NpmJson,
    Bun,
    Pnpm,
    Yarn,
    Other,
}

struct Inspector<'a> {
    file: &'a DiffFile<'a>,
    kind: LockKind,
    out: Vec<Finding<'a>>,
    active_entry_pkg: Option<String>,
    active_context_alias_name: Option<String>,
    npm_depth: i64,
    bun_entry_pkg: Option<String>,
    bun_expect_first_item: bool,
}

impl<'a> Inspector<'a> {
    fn is_npm_json(&self) -> bool {
        self.kind == LockKind::NpmJson
    }

    fn is_json_lock(&self) -> bool {
        matches!(self.kind, LockKind::NpmJson | LockKind::Bun)
    }

    fn is_yaml_lock(&self) -> bool {
        matches!(self.kind, LockKind::Pnpm | LockKind::Yarn)
    }

    fn reset(&mut self) {
        self.active_entry_pkg = None;
        self.active_context_alias_name = None;
        self.npm_depth = 0;
        self.bun_entry_pkg = None;
        self.bun_expect_first_item = false;
    }

    fn flag(&mut self, line: JsNumber, reason: String, raw: &'a str) {
        jsre::count_item(super::MAX_VIOLATIONS);
        self.out.push(Finding {
            line,
            reason,
            content: raw,
        });
    }

    fn update_npm_state(&mut self, raw: &str, kind: HunkKind) {
        if let Some(open) = NPM_NODE_MODULES_OPEN_RE.captures(raw)
            && let Some(full) = open.get(raw, 2).filter(|f| !f.is_empty())
        {
            let pkg = match full.rfind("node_modules/") {
                Some(idx) => &full[idx + "node_modules/".len()..],
                None => full,
            };
            self.active_entry_pkg = Some(pkg.to_string());
            self.active_context_alias_name = None;
            self.npm_depth = count_brace_delta(raw).max(1);
            return;
        }
        if self.active_entry_pkg.is_some() {
            if kind == HunkKind::Context && self.npm_depth == 1 {
                for alias in NPM_NAME_FIELD_RE.captures_all(raw) {
                    if let Some(name) = alias.get(raw, 1).filter(|n| !n.is_empty()) {
                        self.active_context_alias_name = Some(name.to_string());
                    }
                }
            }
            self.npm_depth += count_brace_delta(raw);
            if self.npm_depth <= 0 {
                self.active_entry_pkg = None;
                self.active_context_alias_name = None;
                self.npm_depth = 0;
            }
        }
    }

    fn update_bun_context(&mut self, raw: &str) {
        if let Some(open) = BUN_ARRAY_OPEN_RE.captures(raw)
            && let Some(key) = open.get(raw, 1).filter(|k| !k.is_empty())
        {
            self.bun_entry_pkg = Some(extract_bun_expected_pkg(key));
            self.bun_expect_first_item =
                !BUN_FIRST_STRING_RE.is_match(open.get(raw, 2).unwrap_or(""));
            return;
        }
        if self.bun_expect_first_item && BUN_FIRST_STRING_RE.is_match(raw) {
            self.bun_expect_first_item = false;
        }
    }

    fn check_bun_added(&mut self, scrubbed: &str) -> Option<String> {
        let open = BUN_ARRAY_OPEN_RE.captures(scrubbed).and_then(|caps| {
            caps.get(scrubbed, 1)
                .filter(|k| !k.is_empty())
                .map(|k| (k.to_string(), caps))
        });
        if let Some((key, caps)) = open {
            let entry = extract_bun_expected_pkg(&key);
            self.bun_entry_pkg = Some(entry);
            let rest = caps.get(scrubbed, 2).unwrap_or("");
            let first = BUN_FIRST_STRING_RE
                .captures(rest)
                .and_then(|c| c.get(rest, 1).filter(|s| !s.is_empty()).map(str::to_string));
            return match first {
                Some(spec) => {
                    self.bun_expect_first_item = false;
                    self.bun_mismatch(&spec)
                }
                None => {
                    self.bun_expect_first_item = true;
                    None
                }
            };
        }
        if self.bun_expect_first_item {
            let first = BUN_FIRST_STRING_RE.captures(scrubbed).and_then(|c| {
                c.get(scrubbed, 1)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            });
            if let Some(spec) = first {
                self.bun_expect_first_item = false;
                return self.bun_mismatch(&spec);
            }
        }
        None
    }

    fn bun_mismatch(&self, spec: &str) -> Option<String> {
        let actual = strip_pkg_version_suffix(spec)?;
        let entry = self.bun_entry_pkg.as_deref().unwrap_or("");
        (actual != entry).then(|| {
            format!("Bun lockfile entry '{entry}' resolves to mismatched package '{actual}'")
        })
    }

    fn structural_reason(&self, scrubbed: &str) -> Option<String> {
        let path = &self.file.path;
        if self.is_json_lock() {
            if let Some(json_err) = is_disallowed_json_structure_line(scrubbed) {
                return Some(format!("{json_err} in lockfile '{path}' is blocked"));
            }
            if self.is_npm_json() && scrubbed.matches("node_modules/").count() > 1 {
                return Some(format!(
                    "Multiple node_modules entries on one line in lockfile '{path}' are blocked"
                ));
            }
            if self.kind == LockKind::Bun && BUN_ENTRY_RE.captures_all(scrubbed).len() > 1 {
                return Some(format!(
                    "Multiple bun lockfile entries on one line in '{path}' are blocked"
                ));
            }
        } else if JSON_UNICODE_ESCAPE_RE.is_match(scrubbed)
            || TRAILING_BACKSLASH_RE.is_match(scrubbed)
            || JSON_LEADING_COLON_RE.is_match(scrubbed)
        {
            return Some(format!(
                "Encoded escape, line continuation, or leading ':' in lockfile '{path}' is blocked"
            ));
        }
        if self.is_yaml_lock()
            && (has_unclosed_quote(scrubbed, true)
                || has_yaml_inline_comment(scrubbed)
                || LOCKFILE_YAML_FLOW_HEADER_RE.is_match(scrubbed)
                || LOCKFILE_YAML_SMUGGLE_RE.is_match(scrubbed)
                || LOCKFILE_YAML_DISALLOWED_VALUE_SCHEME_RE.is_match(scrubbed))
        {
            return Some(format!(
                "Disallowed YAML construct, inline comment, flow header, or local/git protocol value in lockfile '{path}'"
            ));
        }
        if LOCKFILE_SPLIT_KEY_RE.is_match(scrubbed)
            || LOCKFILE_BARE_SCHEME_LINE_RE.is_match(scrubbed)
        {
            return Some(format!(
                "Split key-without-value or bare protocol line in lockfile '{path}' is blocked"
            ));
        }
        if LOCKFILE_STRUCTURAL_BLOCK_RE.is_match(scrubbed) || GIT_AT_RE.is_match(scrubbed) {
            return Some(format!(
                "Unpinned git/local/link/directory dependency source in lockfile '{path}'"
            ));
        }
        None
    }

    fn kind_specific_reason(&mut self, scrubbed: &str) -> Option<String> {
        let file = self.file;
        let path = &file.path;
        match self.kind {
            LockKind::NpmJson => {
                for caps in NPM_NAME_FIELD_RE.captures_all(scrubbed) {
                    let Some(name) = caps.get(scrubbed, 1).filter(|n| !n.is_empty()) else {
                        continue;
                    };
                    if Some(name) != self.active_entry_pkg.as_deref() {
                        let entry = self.active_entry_pkg.as_deref().unwrap_or("<unknown>");
                        return Some(format!(
                            "Lockfile entry '{entry}' sets mismatched package name '{name}'"
                        ));
                    }
                }
                None
            }
            LockKind::Pnpm => {
                let bad = (LOCKFILE_PNPM_VERSION_LINE_RE.is_match(scrubbed)
                    && !LOCKFILE_PNPM_VALID_VERSION_RE.is_match(scrubbed))
                    || LOCKFILE_PNPM_FLOW_VER_RE.is_match(scrubbed)
                    || LOCKFILE_PNPM_SNAPSHOT_ALIAS_RE.is_match(scrubbed);
                bad.then(|| {
                    format!(
                        "Non-canonical, flow-mapped, or package-aliased version entry in pnpm lockfile '{path}' is blocked"
                    )
                })
            }
            LockKind::Yarn => {
                let caps = YARN_BERRY_RES_RE.captures(scrubbed)?;
                let value = caps.get(scrubbed, 1).filter(|v| !v.is_empty())?;
                if !YARN_NPM_ALIAS_RE.is_match(value) {
                    return None;
                }
                let res_pkg = strip_pkg_version_suffix(value);
                let entry = self.active_entry_pkg.as_deref();
                if entry.is_none() || res_pkg != entry {
                    return Some(format!(
                        "Yarn resolution package '{}' does not match entry '{}'",
                        res_pkg.unwrap_or(value),
                        entry.unwrap_or("<unknown>")
                    ));
                }
                None
            }
            LockKind::Bun => self.check_bun_added(scrubbed),
            LockKind::Other => None,
        }
    }

    fn protocol_reason(&self, scrubbed: &str) -> Option<String> {
        let path = &self.file.path;
        for caps in LOCKFILE_AT_PROTOCOL_RE.captures_all(scrubbed) {
            let proto = caps.get(scrubbed, 1).unwrap_or("").to_lowercase();
            let rest = caps.get(scrubbed, 2).unwrap_or("");
            if proto == "patch" && YARN_BUILTIN_COMPAT_PATCH_RE.is_match(rest) {
                continue;
            }
            if !SAFE_PROTOCOLS.contains(&proto.as_str()) {
                return Some(format!(
                    "Disallowed protocol '{proto}:' in lockfile '{path}'"
                ));
            }
        }
        for caps in LOCKFILE_VERSION_FIELD_RE.captures_all(scrubbed) {
            let value = caps.get(scrubbed, 1).unwrap_or("");
            let proto = value[..value.find(':').unwrap_or(value.len())].to_lowercase();
            if !SAFE_PROTOCOLS.contains(&proto.as_str()) {
                return Some(format!(
                    "Disallowed version/specifier protocol '{proto}:' in lockfile '{path}'"
                ));
            }
        }
        None
    }

    fn location_reason(&self, scrubbed: &str) -> Option<String> {
        let expected: Option<&str> = if self.is_npm_json() {
            self.active_context_alias_name
                .as_deref()
                .or(self.active_entry_pkg.as_deref())
        } else {
            self.active_entry_pkg.as_deref()
        };
        let require_header = matches!(
            self.kind,
            LockKind::NpmJson | LockKind::Pnpm | LockKind::Yarn
        );
        for caps in LOCKFILE_LOCATION_FIELD_RE.captures_all(scrubbed) {
            let value = trim(
                caps.get(scrubbed, 1)
                    .or(caps.get(scrubbed, 2))
                    .unwrap_or(""),
            );
            if value.is_empty() {
                continue;
            }
            if let Err(reason) = is_allowed_lockfile_https_url(value, expected, require_header) {
                return Some(reason);
            }
        }
        for caps in LOCKFILE_ANY_SCHEME_URI_RE.captures_all(scrubbed) {
            let whole = caps.get(scrubbed, 0).unwrap_or("");
            if let Err(reason) = is_allowed_lockfile_https_url(whole, expected, require_header) {
                return Some(reason);
            }
        }
        None
    }

    fn inspect_added(&mut self, raw: &'a str, line: JsNumber) {
        let scrubbed = CARGO_OFFICIAL_INDEX_QUOTED_RE.replace_all(raw, "\"\"");
        let reason = self
            .structural_reason(&scrubbed)
            .or_else(|| self.kind_specific_reason(&scrubbed))
            .or_else(|| self.protocol_reason(&scrubbed))
            .or_else(|| self.location_reason(&scrubbed));
        if let Some(reason) = reason {
            self.flag(line, reason, raw);
        }
    }
}

pub fn inspect_lockfile_file<'a>(file: &'a DiffFile<'a>) -> Vec<Finding<'a>> {
    let name = basename_of(&file.path);
    let kind = match name {
        "package-lock.json" | "npm-shrinkwrap.json" => LockKind::NpmJson,
        "bun.lock" => LockKind::Bun,
        "pnpm-lock.yaml" => LockKind::Pnpm,
        "yarn.lock" => LockKind::Yarn,
        _ => LockKind::Other,
    };
    let mut inspector = Inspector {
        file,
        kind,
        out: Vec::new(),
        active_entry_pkg: None,
        active_context_alias_name: None,
        npm_depth: 0,
        bun_entry_pkg: None,
        bun_expect_first_item: false,
    };
    for ev in &file.hunk_events {
        if jsre::budget_exhausted() {
            break;
        }
        match ev.kind {
            HunkKind::HunkStart => {
                inspector.reset();
                continue;
            }
            HunkKind::Removed => continue,
            HunkKind::Context | HunkKind::Added => {}
        }
        let raw = &ev.content;
        match kind {
            LockKind::NpmJson => inspector.update_npm_state(raw, ev.kind),
            LockKind::Yarn => {
                if YARN_HEADER_START_RE.is_match(raw) && trim_end(raw).ends_with(':') {
                    let header = parse_yarn_header_descriptors(raw);
                    inspector.active_entry_pkg = header.pkg;
                    if header.mixed_or_aliased && ev.kind == HunkKind::Added {
                        let reason = format!(
                            "Yarn lockfile header mixes distinct package names or embeds an npm alias in '{}'",
                            file.path
                        );
                        inspector.flag(ev.line, reason, raw);
                        continue;
                    }
                }
            }
            LockKind::Pnpm => {
                if let Some(caps) = PNPM_PKG_HEADER_RE.captures(raw)
                    && let Some(spec) = caps.get(raw, 1).filter(|s| !s.is_empty())
                {
                    inspector.active_entry_pkg = strip_pkg_version_suffix(spec).map(str::to_string);
                }
            }
            LockKind::Bun | LockKind::Other => {}
        }
        if ev.kind != HunkKind::Added {
            if kind == LockKind::Bun {
                inspector.update_bun_context(raw);
            }
            continue;
        }
        inspector.inspect_added(raw, ev.line);
    }
    inspector.out
}
