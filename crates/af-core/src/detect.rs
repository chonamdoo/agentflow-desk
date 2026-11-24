//! Stack detection (design §6 `stack detect`, §7.1; R15 r1 §2.3·D-P8;
//! §20.2 PR 7; §32.8): `detect(tree, rules) → candidates` as a pure function.
//!
//! The caller scans the working tree (IO lives outside this crate) into a
//! [`Tree`]: every directory it met with the facts the rules need (depth,
//! symlink, git-ignored, nested checkout) and, for directories it walked,
//! the manifest files the rules name. Whether a directory is walked is
//! decided here ([`skip_reason`]) so the scanner and this function agree —
//! including the platform folders an app root owns, which the scanner never
//! opens.
//!
//! Detection is a proposal: it records nothing, and `start` (feat/1-start-ws)
//! is the only reader that turns candidates into a pin. A damaged signal
//! file is an `error` candidate, never an empty answer.
//!
//! Every literal the classification uses lives in [`RULES`]; the digest
//! ([`rules_digest`]) is computed from that same table plus
//! [`Rules::revision`], which is bumped whenever logic that is not a table
//! entry changes. The golden-digest unit test and the fixture corpus
//! `tests/fixtures/stack-detect/corpus.json` pin it.

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use serde::Serialize;
use serde_json::{Value, json};

use crate::ledger::{canonical, sha256_hex};

/// A manifest file name, whether its bytes are read, and the rule named by
/// its `error` signal when it is damaged.
pub struct Manifest {
    pub name: &'static str,
    pub read: bool,
    pub family: &'static str,
}

/// `(match, profile, rule)`.
pub type Claim = (&'static str, &'static str, &'static str);

pub struct PackageJson {
    pub file: &'static str,
    pub fields: &'static [&'static str],
    pub keys: &'static [Claim],
    /// `(marker file, profile, rule)` when no key matched and the marker exists.
    pub with_marker: Claim,
    /// `(profile, rule)` otherwise.
    pub otherwise: (&'static str, &'static str),
}

pub struct Pubspec {
    pub file: &'static str,
    pub key: &'static str,
    pub value: &'static str,
    pub comment: u8,
    pub profile: &'static str,
    pub rule: &'static str,
}

pub struct Gradle {
    pub build_files: &'static [&'static str],
    pub settings_files: &'static [&'static str],
    pub line_comment: &'static str,
    pub block_comment: (&'static str, &'static str),
    /// Declaration forms: `id("…")`/`id '…'`, `apply plugin: '…'`,
    /// `apply(plugin = "…")`, `alias(<catalog>.plugins.<key>)`.
    pub declarations: &'static [&'static str],
    pub catalog_dir: &'static str,
    pub catalog_file: &'static str,
    pub catalog_accessor: &'static str,
    pub catalog_section: &'static str,
    pub catalog_separators: &'static [char],
    pub plugins: &'static [Claim],
    pub unclassified: &'static [&'static str],
    pub unclassified_rule: &'static str,
}

pub struct Rules {
    pub revision: u32,
    pub default_max_depth: u32,
    pub max_depth_limit: u32,
    pub max_manifest_bytes: usize,
    /// Decoding: a byte order mark is damage; other invalid UTF-8 is decoded
    /// lossily and detection goes on (v1 `test_non_utf8_build_files_match_javascript_detection`).
    pub bom: &'static [u8],
    pub fixed_dirs: &'static [&'static str],
    pub nested_checkout: &'static str,
    /// The order in which a directory's skip reason is decided.
    pub skip_order: &'static [&'static str],
    pub owned_dirs: &'static [(&'static str, &'static [&'static str])],
    /// App profiles whose root's own Gradle files carry no signal.
    pub precedence: &'static [&'static str],
    pub manifests: &'static [Manifest],
    pub package_json: PackageJson,
    pub pubspec: Pubspec,
    pub gradle: Gradle,
    pub pom: (&'static str, &'static str, &'static str, &'static str),
    /// `(file, profile, rule)`: the file's presence is the signal.
    pub presence: &'static [Claim],
    pub symlink_error: &'static str,
    pub not_regular_error: &'static str,
}

/// The built-in rules (v1 classification carried over; §32.8).
pub const RULES: Rules = Rules {
    revision: 2,
    default_max_depth: 3,
    max_depth_limit: 64,
    max_manifest_bytes: 1 << 20,
    bom: b"\xEF\xBB\xBF",
    fixed_dirs: &[
        ".agent-flow",
        ".dart_tool",
        ".gradle",
        ".next",
        ".venv",
        "Pods",
        "__pycache__",
        "build",
        "dist",
        "node_modules",
        "target",
    ],
    nested_checkout: ".git",
    skip_order: &[
        "fixed_name",
        "depth",
        "symlink",
        "owned",
        "nested_checkout",
        "ignored",
    ],
    owned_dirs: &[
        (
            "flutter",
            &["android", "ios", "linux", "macos", "web", "windows"],
        ),
        ("react-native", &["android", "ios"]),
    ],
    precedence: &["flutter", "react-native"],
    manifests: &[
        Manifest {
            name: "Package.swift",
            read: false,
            family: "Package.swift",
        },
        Manifest {
            name: "build.gradle",
            read: true,
            family: "gradle",
        },
        Manifest {
            name: "build.gradle.kts",
            read: true,
            family: "gradle",
        },
        Manifest {
            name: "libs.versions.toml",
            read: true,
            family: "gradle",
        },
        Manifest {
            name: "package.json",
            read: true,
            family: "package.json",
        },
        Manifest {
            name: "pom.xml",
            read: true,
            family: "pom.xml",
        },
        Manifest {
            name: "pubspec.yaml",
            read: true,
            family: "pubspec.yaml",
        },
        Manifest {
            name: "pyproject.toml",
            read: false,
            family: "pyproject.toml",
        },
        Manifest {
            name: "settings.gradle",
            read: true,
            family: "gradle",
        },
        Manifest {
            name: "settings.gradle.kts",
            read: true,
            family: "gradle",
        },
        Manifest {
            name: "tsconfig.json",
            read: false,
            family: "tsconfig.json",
        },
    ],
    package_json: PackageJson {
        file: "package.json",
        fields: &["dependencies", "devDependencies"],
        keys: &[
            ("react-native", "react-native", "package.json:react-native"),
            ("next", "nextjs", "package.json:next"),
        ],
        with_marker: ("tsconfig.json", "typescript", "tsconfig.json"),
        otherwise: ("node", "package.json"),
    },
    pubspec: Pubspec {
        file: "pubspec.yaml",
        key: "sdk:",
        value: "flutter",
        comment: b'#',
        profile: "flutter",
        rule: "pubspec.yaml:flutter-sdk",
    },
    gradle: Gradle {
        build_files: &["build.gradle", "build.gradle.kts"],
        settings_files: &["settings.gradle", "settings.gradle.kts"],
        line_comment: "//",
        block_comment: ("/*", "*/"),
        declarations: &["id", "apply plugin:", "apply(plugin =", "alias"],
        catalog_dir: "gradle",
        catalog_file: "libs.versions.toml",
        catalog_accessor: "libs.plugins.",
        catalog_section: "plugins",
        catalog_separators: &['-', '_', '.'],
        plugins: &[
            (
                "com.android.application",
                "android",
                "gradle:android-plugin",
            ),
            ("com.android.library", "android", "gradle:android-plugin"),
            ("io.ktor.plugin", "ktor", "gradle:ktor-plugin"),
            ("org.springframework.boot", "spring", "gradle:spring-boot"),
        ],
        unclassified: &["android", "ktor", "spring"],
        unclassified_rule: "gradle:unclassified",
    },
    pom: (
        "pom.xml",
        "org.springframework.boot",
        "spring",
        "pom.xml:spring-boot",
    ),
    presence: &[
        ("pyproject.toml", "python", "pyproject.toml"),
        ("Package.swift", "ios", "Package.swift"),
    ],
    symlink_error: "is a symbolic link (not followed)",
    not_regular_error: "is not a regular file",
};

pub const DEFAULT_MAX_DEPTH: u32 = RULES.default_max_depth;
pub const MAX_DEPTH_LIMIT: u32 = RULES.max_depth_limit;
pub const MAX_MANIFEST_BYTES: usize = RULES.max_manifest_bytes;

/// Every profile the rules can name (all must be in the built-in catalog).
pub fn profiles() -> BTreeSet<&'static str> {
    let r = &RULES;
    r.package_json
        .keys
        .iter()
        .chain(r.gradle.plugins)
        .chain(r.presence)
        .map(|(_, p, _)| *p)
        .chain([
            r.package_json.with_marker.1,
            r.package_json.otherwise.0,
            r.pubspec.profile,
            r.pom.2,
        ])
        .chain(r.gradle.unclassified.iter().copied())
        .chain(r.owned_dirs.iter().map(|(p, _)| *p))
        .chain(r.precedence.iter().copied())
        .collect()
}

/// The rules as canonical data: the input of [`rules_digest`]. Built from
/// [`RULES`] only.
pub fn rules_value() -> Value {
    let r = &RULES;
    let claims = |items: &[Claim]| -> Vec<Value> {
        items
            .iter()
            .map(|(m, p, rule)| json!({"match": m, "profile": p, "rule": rule}))
            .collect()
    };
    let g = &r.gradle;
    json!({
        "revision": r.revision,
        "default_max_depth": r.default_max_depth,
        "max_depth_limit": r.max_depth_limit,
        "max_manifest_bytes": r.max_manifest_bytes,
        "bom": hex::encode(r.bom),
        "fixed_dirs": r.fixed_dirs,
        "nested_checkout": r.nested_checkout,
        "skip_order": r.skip_order,
        "owned_dirs": r.owned_dirs.iter().map(|(p, d)| json!({"profile": p, "dirs": d})).collect::<Vec<_>>(),
        "precedence": r.precedence,
        "manifests": r.manifests.iter().map(|m| json!({"name": m.name, "read": m.read, "family": m.family})).collect::<Vec<_>>(),
        "package_json": {
            "file": r.package_json.file,
            "fields": r.package_json.fields,
            "keys": claims(r.package_json.keys),
            "with_marker": claims(&[r.package_json.with_marker]),
            "otherwise": {"profile": r.package_json.otherwise.0, "rule": r.package_json.otherwise.1},
        },
        "pubspec": {
            "file": r.pubspec.file, "key": r.pubspec.key, "value": r.pubspec.value,
            "comment": char::from(r.pubspec.comment).to_string(),
            "profile": r.pubspec.profile, "rule": r.pubspec.rule,
        },
        "gradle": {
            "build_files": g.build_files,
            "settings_files": g.settings_files,
            "line_comment": g.line_comment,
            "block_comment": [g.block_comment.0, g.block_comment.1],
            "declarations": g.declarations,
            "catalog": {
                "dir": g.catalog_dir, "file": g.catalog_file, "accessor": g.catalog_accessor,
                "section": g.catalog_section,
                "separators": g.catalog_separators.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
            },
            "plugins": claims(g.plugins),
            "unclassified": {"profiles": g.unclassified, "rule": g.unclassified_rule},
        },
        "pom": {"file": r.pom.0, "match": r.pom.1, "profile": r.pom.2, "rule": r.pom.3},
        "presence": claims(r.presence),
        "errors": {"symlink": r.symlink_error, "not_regular": r.not_regular_error},
    })
}

/// `detect_rules_digest`: sha256 of the canonical JSON of [`rules_value`].
pub fn rules_digest() -> String {
    sha256_hex(&canonical(&rules_value()))
}

/// What the scanner found for one manifest name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// The bytes of a regular file (only for manifests the rules read).
    Bytes(Vec<u8>),
    /// A regular file whose presence is the signal.
    Present,
    /// A symbolic link: never followed.
    Symlink,
    /// Excluded by git (`check-ignore`): reported as `ignored`.
    Ignored,
    /// Not readable as a regular file (the reason).
    Unreadable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub content: Content,
}

/// One directory of the tree. `path` is `.` or a `/`-joined relative path
/// (already escaped for output); `depth` counts its components.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dir {
    pub path: String,
    pub depth: u32,
    /// A symbolic link to a directory (never followed).
    pub symlink: bool,
    pub ignored: bool,
    pub nested_checkout: bool,
    /// Manifest files (walked directories only).
    pub files: Vec<File>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree {
    pub dirs: Vec<Dir>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Depth,
    Ignored,
    Fixed,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub reason: SkipReason,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Exact,
    Ambiguous,
    Error,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Signal {
    pub path: String,
    pub rule: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub root: String,
    pub profile: Option<String>,
    pub signals: Vec<Signal>,
    pub confidence: Confidence,
    /// Always present: `null` unless `confidence` is `error` (§32.8).
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<Skipped>,
    pub detect_rules_digest: String,
    pub max_depth: u32,
}

fn last_component(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn join(dir: &str, name: &str) -> String {
    if dir == "." {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

/// The parent path of a non-root path.
pub fn parent(path: &str) -> Option<&str> {
    if path == "." {
        None
    } else {
        Some(path.rfind('/').map_or(".", |i| &path[..i]))
    }
}

fn file<'a>(dir: &'a Dir, name: &str) -> Option<&'a File> {
    dir.files.iter().find(|f| f.name == name)
}

/// Why a directory is not walked, if it is not; `parent` is the directory
/// it was found in (its manifests decide the folders an app root owns).
/// The root (`.`) is always walked. Order: [`Rules::skip_order`].
pub fn skip_reason(dir: &Dir, parent: Option<&Dir>, max_depth: u32) -> Option<SkipReason> {
    if dir.path == "." {
        return None;
    }
    let name = last_component(&dir.path);
    let owned = parent.is_some_and(|p| {
        app_profiles(p).iter().any(|profile| {
            RULES
                .owned_dirs
                .iter()
                .any(|(owner, dirs)| owner == profile && dirs.contains(&name))
        })
    });
    if RULES.fixed_dirs.contains(&name) {
        Some(SkipReason::Fixed)
    } else if dir.depth > max_depth {
        Some(SkipReason::Depth)
    } else if dir.symlink || owned || dir.nested_checkout {
        Some(SkipReason::Fixed)
    } else if dir.ignored {
        Some(SkipReason::Ignored)
    } else {
        None
    }
}

/// UTF-8 text of a manifest: a byte order mark is damage; any other
/// invalid byte is replaced and reading goes on.
fn decode(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(RULES.bom) {
        return Err("starts with a byte order mark".to_owned());
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// A manifest as the rules see it.
enum Read {
    Absent,
    Present,
    Text(String),
    Damaged(String),
}

fn read(dir: &Dir, name: &str) -> Read {
    match file(dir, name).map(|f| &f.content) {
        None | Some(Content::Ignored) => Read::Absent,
        Some(Content::Present) => Read::Present,
        Some(Content::Bytes(b)) => match decode(b) {
            Ok(text) => Read::Text(text),
            Err(why) => Read::Damaged(why),
        },
        Some(Content::Symlink) => Read::Damaged(RULES.symlink_error.to_owned()),
        Some(Content::Unreadable(why)) => Read::Damaged(why.clone()),
    }
}

/// Whether a manifest exists (regular, damaged or not; ignored = absent).
fn exists(dir: &Dir, name: &str) -> bool {
    !matches!(read(dir, name), Read::Absent)
}

/// `package.json` → the matched key claims; empty = no framework key.
fn package_json(text: &str) -> Result<Vec<Claim>, String> {
    let value: Value = serde_json::from_str(text).map_err(|_| "not a JSON object".to_owned())?;
    let object = value.as_object().ok_or("not a JSON object")?;
    let mut found: Vec<Claim> = Vec::new();
    for field in RULES.package_json.fields {
        let Some(deps) = object.get(*field) else {
            continue;
        };
        let deps = deps
            .as_object()
            .ok_or_else(|| format!("`{field}` is not an object"))?;
        for claim in RULES.package_json.keys {
            if deps.contains_key(claim.0) && !found.contains(claim) {
                found.push(*claim);
            }
        }
    }
    Ok(found)
}

/// `sdk: flutter` (quotes and an inline comment are the author's choice).
fn pubspec_matches(text: &str) -> bool {
    let rule = &RULES.pubspec;
    text.lines().any(|line| {
        let Some(rest) = line.trim().strip_prefix(rule.key) else {
            return false;
        };
        let bytes = rest.as_bytes();
        let end = (0..bytes.len())
            .find(|&i| bytes[i] == rule.comment && (i == 0 || bytes[i - 1].is_ascii_whitespace()))
            .unwrap_or(bytes.len());
        let value = rest[..end].trim();
        let unquoted = if value.len() >= 2
            && (value.starts_with('"') && value.ends_with('"')
                || value.starts_with('\'') && value.ends_with('\''))
        {
            &value[1..value.len() - 1]
        } else {
            value
        };
        unquoted == rule.value
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    Str(String),
    Punct(char),
}

/// Kotlin/Groovy tokens with comments removed; strings are kept whole so a
/// comment marker inside a string is not a comment.
fn gradle_tokens(text: &str) -> Vec<Tok> {
    let g = &RULES.gradle;
    let chars: Vec<char> = text.chars().collect();
    let starts = |i: usize, s: &str| {
        s.chars()
            .enumerate()
            .all(|(k, c)| chars.get(i + k) == Some(&c))
    };
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if starts(i, g.line_comment) {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if starts(i, g.block_comment.0) {
            i += g.block_comment.0.len();
            while i < chars.len() && !starts(i, g.block_comment.1) {
                i += 1;
            }
            i += g.block_comment.1.len();
        } else if starts(i, "\"\"\"") {
            i += 3;
            let mut s = String::new();
            while i < chars.len() && !starts(i, "\"\"\"") {
                s.push(chars[i]);
                i += 1;
            }
            i += 3;
            out.push(Tok::Str(s));
        } else if c == '"' || c == '\'' {
            i += 1;
            let mut s = String::new();
            while i < chars.len() && chars[i] != c && chars[i] != '\n' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                }
                s.push(chars[i]);
                i += 1;
            }
            i += 1;
            out.push(Tok::Str(s));
        } else if c.is_alphabetic() || c == '_' {
            let mut s = String::new();
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                s.push(chars[i]);
                i += 1;
            }
            out.push(Tok::Ident(s));
        } else {
            if !c.is_whitespace() {
                out.push(Tok::Punct(c));
            }
            i += 1;
        }
    }
    out
}

/// What a Gradle file declares: plugin ids and catalog alias keys.
#[derive(Default)]
struct Declared {
    ids: Vec<String>,
    aliases: Vec<String>,
}

fn gradle_declarations(text: &str) -> Declared {
    let toks = gradle_tokens(text);
    let ident = |i: usize, s: &str| matches!(toks.get(i), Some(Tok::Ident(x)) if x == s);
    let punct = |i: usize, c: char| matches!(toks.get(i), Some(Tok::Punct(x)) if *x == c);
    let string = |i: usize| match toks.get(i) {
        Some(Tok::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let mut out = Declared::default();
    for i in 0..toks.len() {
        if ident(i, "id") {
            let at = if punct(i + 1, '(') { i + 2 } else { i + 1 };
            if let Some(s) = string(at) {
                out.ids.push(s);
            }
        } else if ident(i, "apply") {
            if ident(i + 1, "plugin") && punct(i + 2, ':') {
                out.ids.extend(string(i + 3));
            } else if punct(i + 1, '(') && ident(i + 2, "plugin") && punct(i + 3, '=') {
                out.ids.extend(string(i + 4));
            }
        } else if ident(i, "alias") && punct(i + 1, '(') {
            let mut parts = Vec::new();
            let mut j = i + 2;
            while let Some(Tok::Ident(part)) = toks.get(j) {
                parts.push(part.clone());
                if punct(j + 1, '.') {
                    j += 2;
                } else {
                    j += 1;
                    break;
                }
            }
            if punct(j, ')') && !parts.is_empty() {
                let accessor = parts.join(".");
                if let Some(key) = accessor.strip_prefix(RULES.gradle.catalog_accessor) {
                    out.aliases.push(key.to_owned());
                }
            }
        }
    }
    out
}

fn catalog_key(key: &str) -> String {
    key.trim()
        .trim_matches('"')
        .chars()
        .map(|c| {
            if RULES.gradle.catalog_separators.contains(&c) {
                '.'
            } else {
                c
            }
        })
        .collect()
}

/// `[plugins]` of a version catalog: accessor key → plugin id.
fn catalog_plugins(text: &str) -> BTreeMap<String, String> {
    let section = RULES.gradle.catalog_section;
    let mut out = BTreeMap::new();
    let mut table: Option<String> = None; // Some("") = [plugins], Some(key) = [plugins.key]
    let quoted = |v: &str| -> Option<String> {
        let v = v.trim();
        let rest = v.strip_prefix('"')?;
        Some(rest[..rest.find('"')?].to_owned())
    };
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let name = header.trim_end_matches(']').trim();
            table = if name == section {
                Some(String::new())
            } else {
                name.strip_prefix(section)
                    .and_then(|r| r.strip_prefix('.'))
                    .map(catalog_key)
            };
            continue;
        }
        let (Some(t), Some((key, value))) = (&table, line.split_once('=')) else {
            continue;
        };
        if !t.is_empty() {
            if key.trim() == "id"
                && let Some(id) = quoted(value)
            {
                out.insert(t.clone(), id);
            }
            continue;
        }
        let value = value.trim();
        let id = if value.starts_with('{') {
            value
                .trim_matches(|c| c == '{' || c == '}')
                .split(',')
                .filter_map(|part| part.split_once('='))
                .find(|(k, _)| k.trim() == "id")
                .and_then(|(_, v)| quoted(v))
        } else {
            quoted(value).map(|s| s.split(':').next().unwrap_or("").to_owned())
        };
        if let Some(id) = id {
            out.insert(catalog_key(key), id);
        }
    }
    out
}

/// The non-Gradle claims and damage of one directory.
#[derive(Default)]
struct Own {
    claims: BTreeMap<&'static str, BTreeSet<Signal>>,
    damage: BTreeMap<Signal, String>,
}

fn signal(path: String, rule: &str) -> Signal {
    Signal {
        path,
        rule: rule.to_owned(),
    }
}

fn family(name: &str) -> &'static str {
    RULES
        .manifests
        .iter()
        .find(|m| m.name == name)
        .map_or("manifest", |m| m.family)
}

fn own_claims(dir: &Dir) -> Own {
    let r = &RULES;
    let path = |name: &str| join(&dir.path, name);
    let mut own = Own::default();
    let damage = |own: &mut Own, name: &str, why: String| {
        let p = path(name);
        own.damage
            .insert(signal(p.clone(), family(name)), format!("{p}: {why}"));
    };
    let pj = &r.package_json;
    let marker = pj.with_marker.0;
    if let Read::Damaged(why) = read(dir, marker) {
        damage(&mut own, marker, why);
    }
    match read(dir, pj.file) {
        Read::Damaged(why) => damage(&mut own, pj.file, why),
        Read::Text(text) => match package_json(&text) {
            Err(why) => damage(&mut own, pj.file, why),
            Ok(found) if !found.is_empty() => {
                for (_, profile, rule) in found {
                    own.claims
                        .entry(profile)
                        .or_default()
                        .insert(signal(path(pj.file), rule));
                }
            }
            Ok(_) => {
                let base = signal(path(pj.file), pj.otherwise.1);
                if matches!(read(dir, marker), Read::Present | Read::Text(_)) {
                    let set = own.claims.entry(pj.with_marker.1).or_default();
                    set.insert(base);
                    set.insert(signal(path(marker), pj.with_marker.2));
                } else {
                    own.claims.entry(pj.otherwise.0).or_default().insert(base);
                }
            }
        },
        Read::Absent | Read::Present => {}
    }
    match read(dir, r.pubspec.file) {
        Read::Damaged(why) => damage(&mut own, r.pubspec.file, why),
        Read::Text(text) if pubspec_matches(&text) => {
            own.claims
                .entry(r.pubspec.profile)
                .or_default()
                .insert(signal(path(r.pubspec.file), r.pubspec.rule));
        }
        _ => {}
    }
    let (pom, needle, profile, rule) = r.pom;
    match read(dir, pom) {
        Read::Damaged(why) => damage(&mut own, pom, why),
        Read::Text(text) if text.contains(needle) => {
            own.claims
                .entry(profile)
                .or_default()
                .insert(signal(path(pom), rule));
        }
        _ => {}
    }
    for (name, profile, rule) in r.presence {
        match read(dir, name) {
            Read::Damaged(why) => damage(&mut own, name, why),
            Read::Present | Read::Text(_) => {
                own.claims
                    .entry(profile)
                    .or_default()
                    .insert(signal(path(name), rule));
            }
            Read::Absent => {}
        }
    }
    own
}

/// The app profiles (precedence) a directory claims by itself.
fn app_profiles(dir: &Dir) -> Vec<&'static str> {
    let own = own_claims(dir);
    RULES
        .precedence
        .iter()
        .copied()
        .filter(|p| own.claims.contains_key(p))
        .collect()
}

/// What one root accumulates before it becomes candidates.
#[derive(Default)]
struct Root {
    claims: BTreeMap<&'static str, BTreeSet<Signal>>,
    gradle_claims: BTreeMap<&'static str, BTreeSet<Signal>>,
    gradle_files: BTreeSet<Signal>,
    damage: BTreeMap<Signal, String>,
}

/// The walked directories, by path.
type Walked<'a> = BTreeMap<&'a str, &'a Dir>;

/// The Gradle build root of `dir`: the nearest walked ancestor-or-self with
/// a settings file, else `dir` itself.
fn gradle_root<'a>(dir: &'a Dir, walked: &Walked<'a>) -> &'a Dir {
    let mut at = Some(dir.path.as_str());
    while let Some(path) = at {
        if let Some(candidate) = walked.get(path)
            && RULES
                .gradle
                .settings_files
                .iter()
                .any(|s| exists(candidate, s))
        {
            return candidate;
        }
        at = parent(path);
    }
    dir
}

fn classify_gradle<'a>(dir: &'a Dir, walked: &Walked<'a>, roots: &mut BTreeMap<String, Root>) {
    let g = &RULES.gradle;
    let names: Vec<&str> = g
        .build_files
        .iter()
        .chain(g.settings_files)
        .copied()
        .collect();
    if !names.iter().any(|n| exists(dir, n)) || !app_profiles(dir).is_empty() {
        // An app root's own Gradle files carry no signal (precedence).
        return;
    }
    let build = gradle_root(dir, walked);
    // A module of an app root's build is its own root: precedence never
    // erases a non-owned module.
    let target = if build.path != dir.path && !app_profiles(build).is_empty() {
        dir.path.clone()
    } else {
        build.path.clone()
    };
    let catalog_dir = walked
        .get(join(&build.path, g.catalog_dir).as_str())
        .copied();
    let catalog_path = join(&join(&build.path, g.catalog_dir), g.catalog_file);
    let root = roots.entry(target).or_default();
    for name in names {
        let path = join(&dir.path, name);
        match read(dir, name) {
            Read::Damaged(why) => {
                root.damage
                    .insert(signal(path.clone(), family(name)), format!("{path}: {why}"));
            }
            Read::Text(text) => {
                root.gradle_files
                    .insert(signal(path.clone(), g.unclassified_rule));
                let declared = gradle_declarations(&text);
                let mut ids = declared.ids;
                if !declared.aliases.is_empty() {
                    match catalog_dir.map_or(Read::Absent, |d| read(d, g.catalog_file)) {
                        Read::Text(catalog) => {
                            let table = catalog_plugins(&catalog);
                            ids.extend(
                                declared
                                    .aliases
                                    .iter()
                                    .filter_map(|a| table.get(&catalog_key(a)).cloned()),
                            );
                        }
                        Read::Damaged(why) => {
                            root.damage.insert(
                                signal(catalog_path.clone(), family(g.catalog_file)),
                                format!("{catalog_path}: {why}"),
                            );
                        }
                        Read::Absent | Read::Present => {}
                    }
                }
                for (id, profile, rule) in g.plugins {
                    if ids.iter().any(|x| x == id) {
                        root.gradle_claims
                            .entry(profile)
                            .or_default()
                            .insert(signal(path.clone(), rule));
                    }
                }
            }
            Read::Absent | Read::Present => {}
        }
    }
}

/// The candidates and skipped entries of `tree` under the built-in rules.
pub fn detect(tree: &Tree, max_depth: u32) -> Report {
    let mut dirs: Vec<&Dir> = tree.dirs.iter().collect();
    crate::sort::by(&mut dirs, &mut |a, b| {
        (a.depth, &a.path).cmp(&(b.depth, &b.path))
    });

    let mut skipped: Vec<Skipped> = Vec::new();
    let mut walked: Walked = BTreeMap::new();
    for dir in &dirs {
        let parent_dir = match parent(&dir.path) {
            None => None,
            // Below a directory that was not walked: never scanned.
            Some(p) => match walked.get(p) {
                Some(d) => Some(*d),
                None => continue,
            },
        };
        if let Some(reason) = skip_reason(dir, parent_dir, max_depth) {
            skipped.push(Skipped {
                path: dir.path.clone(),
                reason,
            });
            continue;
        }
        for f in &dir.files {
            if f.content == Content::Ignored {
                skipped.push(Skipped {
                    path: join(&dir.path, &f.name),
                    reason: SkipReason::Ignored,
                });
            }
        }
        walked.insert(&dir.path, dir);
    }

    let mut roots: BTreeMap<String, Root> = BTreeMap::new();
    for dir in walked.values() {
        let own = own_claims(dir);
        if !own.claims.is_empty() || !own.damage.is_empty() {
            let root = roots.entry(dir.path.clone()).or_default();
            for (profile, signals) in own.claims {
                root.claims.entry(profile).or_default().extend(signals);
            }
            root.damage.extend(own.damage);
        }
        classify_gradle(dir, &walked, &mut roots);
    }

    let g = &RULES.gradle;
    let mut candidates = Vec::new();
    for (path, root) in roots {
        if let Some((_, why)) = root.damage.iter().next() {
            candidates.push(Candidate {
                root: path.clone(),
                profile: None,
                signals: root.damage.keys().cloned().collect(),
                confidence: Confidence::Error,
                error: Some(why.clone()),
            });
            continue;
        }
        let mut claims = root.claims;
        if root.gradle_claims.is_empty() && !root.gradle_files.is_empty() {
            for profile in g.unclassified {
                claims
                    .entry(profile)
                    .or_default()
                    .extend(root.gradle_files.iter().cloned());
            }
        }
        for (profile, signals) in root.gradle_claims {
            claims.entry(profile).or_default().extend(signals);
        }
        let confidence = if claims.len() == 1 {
            Confidence::Exact
        } else {
            Confidence::Ambiguous
        };
        for (profile, signals) in claims {
            candidates.push(Candidate {
                root: path.clone(),
                profile: Some(profile.to_owned()),
                signals: signals.into_iter().collect(),
                confidence,
                error: None,
            });
        }
    }
    let root_key = |root: &str| (root != ".", root.as_bytes().to_vec());
    crate::sort::by(&mut candidates, &mut |a, b| {
        (root_key(&a.root), &a.profile).cmp(&(root_key(&b.root), &b.profile))
    });
    crate::sort::by(&mut skipped, &mut |a, b| {
        a.path.as_bytes().cmp(b.path.as_bytes())
    });

    Report {
        candidates,
        skipped,
        detect_rules_digest: rules_digest(),
        max_depth,
    }
}

/// Kani bounded proofs (design §32.x feat/1a-fuzz-kani; `cargo kani -p
/// af-core`, docs/fuzzing.md). Only under `cfg(kani)`. `detect()` as a whole
/// reaches serde_json, sha2 and the rule table and exhausts CBMC's memory,
/// as does the Gradle lexer over 2 symbolic characters; this harness covers
/// the walk order `detect()` stands on.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// The ASCII bytes a symbolic text is built from: the separators the
    /// code under proof looks for and one letter.
    const ASCII: [u8; 3] = [b'a', b'/', b'.'];

    /// A symbolic 3-byte text over [`ASCII`] in a stack buffer: CBMC runs
    /// out of memory on a symbolic heap `String`, a symbolic length or
    /// arbitrary bytes through `str::from_utf8`.
    fn any_text(buf: &mut [u8; 3]) -> &str {
        for b in buf.iter_mut() {
            let pick: usize = kani::any();
            kani::assume(pick < ASCII.len());
            *b = ASCII[pick];
        }
        core::str::from_utf8(buf).expect("ASCII")
    }

    /// `parent` of a non-root path is a strict prefix that ends right
    /// before a `/` (or is `.` for a top-level name), for every 3-byte path
    /// over `a`·`/`·`.`: `detect()` walks by (depth, path) and so always
    /// meets a directory's parent before it.
    #[kani::proof]
    #[kani::solver(cadical)]
    #[kani::unwind(5)]
    fn parent_is_a_strict_prefix() {
        let mut buf = [0u8; 3];
        let path = any_text(&mut buf);
        let bytes = path.as_bytes();
        match parent(path) {
            None => unreachable!("a 3-byte path is never the root"),
            Some(p) if p.len() < bytes.len() && bytes[p.len()] == b'/' => {
                assert!(p.as_bytes() == &bytes[..p.len()]);
            }
            Some(p) => assert!(p == "." && !bytes.contains(&b'/')),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// The digest of [`RULES`] at revision 2. A change to the table or to
    /// classification logic must bump `revision`, update this value and the
    /// fixture corpus in the same commit.
    const GOLDEN_RULES_DIGEST: &str =
        "73f35d9cab4aef3409515181fbb6f904601d4e6c113b6c521991bcf5c985c4ed";

    fn dir(path: &str, files: &[(&str, &str)]) -> Dir {
        Dir {
            path: path.to_owned(),
            depth: if path == "." {
                0
            } else {
                path.split('/').count() as u32
            },
            files: files
                .iter()
                .map(|(n, t)| File {
                    name: (*n).to_owned(),
                    content: if RULES.manifests.iter().any(|m| m.name == *n && m.read) {
                        Content::Bytes(t.as_bytes().to_vec())
                    } else {
                        Content::Present
                    },
                })
                .collect(),
            ..Dir::default()
        }
    }

    fn profiles_of(report: &Report) -> Vec<(String, Option<String>, Confidence)> {
        report
            .candidates
            .iter()
            .map(|c| (c.root.clone(), c.profile.clone(), c.confidence))
            .collect()
    }

    #[test]
    fn the_rules_digest_is_the_golden_value() {
        assert_eq!(rules_digest(), GOLDEN_RULES_DIGEST);
    }

    #[test]
    fn the_same_tree_gives_the_same_report_in_any_input_order() {
        let a = dir(".", &[("pyproject.toml", "")]);
        let b = dir(
            "web",
            &[("package.json", "{\"devDependencies\":{\"next\":\"1\"}}")],
        );
        let one = detect(
            &Tree {
                dirs: vec![a.clone(), b.clone()],
            },
            3,
        );
        let two = detect(&Tree { dirs: vec![b, a] }, 3);
        assert_eq!(one, two);
        assert_eq!(
            profiles_of(&one),
            vec![
                (".".into(), Some("python".into()), Confidence::Exact),
                ("web".into(), Some("nextjs".into()), Confidence::Exact),
            ]
        );
    }

    #[test]
    fn only_declarations_outside_comments_name_a_plugin() {
        let ids = |text: &str| gradle_declarations(text).ids;
        assert_eq!(
            ids("plugins { id(\"com.android.application\") }"),
            vec!["com.android.application"]
        );
        assert_eq!(
            ids("plugins { id 'com.android.library' version '8' }"),
            vec!["com.android.library"]
        );
        assert_eq!(
            ids("apply plugin: 'com.android.application'"),
            vec!["com.android.application"]
        );
        assert_eq!(
            ids("apply(plugin = \"io.ktor.plugin\")"),
            vec!["io.ktor.plugin"]
        );
        assert!(ids("/* id(\"com.android.application\") */").is_empty());
        assert!(ids("plugins { } // id(\"com.android.application\")").is_empty());
        assert!(ids("val note = \"com.android.application\"").is_empty());
        assert_eq!(ids("val u = \"https://x\"\nid(\"a\")"), vec!["a"]);
        assert_eq!(
            gradle_declarations("alias(libs.plugins.android.application)").aliases,
            vec!["android.application"]
        );
    }

    #[test]
    fn version_catalog_plugins_resolve_by_normalised_key() {
        let table = catalog_plugins(
            "[plugins]\nandroid-application = { id = \"com.android.application\", version.ref = \"agp\" }\nkotlin_jvm = \"org.jetbrains.kotlin.jvm:2.2.0\"\n[plugins.spring-boot]\nid = \"org.springframework.boot\"\n",
        );
        assert_eq!(
            table.get("android.application").map(String::as_str),
            Some("com.android.application")
        );
        assert_eq!(
            table.get("kotlin.jvm").map(String::as_str),
            Some("org.jetbrains.kotlin.jvm")
        );
        assert_eq!(
            table.get("spring.boot").map(String::as_str),
            Some("org.springframework.boot")
        );
    }

    #[test]
    fn every_gradle_build_without_the_android_plugin_is_never_exact_android() {
        for text in [
            "",
            "plugins { kotlin(\"jvm\") }",
            "// com.android.application\n",
            "x = \"com.android.application\"",
        ] {
            let report = detect(
                &Tree {
                    dirs: vec![dir(".", &[("build.gradle.kts", text)])],
                },
                3,
            );
            assert!(
                !profiles_of(&report).contains(&(
                    ".".into(),
                    Some("android".into()),
                    Confidence::Exact
                )),
                "{text:?}"
            );
            assert!(!report.candidates.is_empty());
        }
    }

    #[test]
    fn damage_is_an_error_candidate_and_invalid_utf8_is_read_lossily() {
        for bytes in [&b"{"[..], b"\xEF\xBB\xBF{}", b"[]"] {
            let mut d = dir(".", &[]);
            d.files.push(File {
                name: "package.json".into(),
                content: Content::Bytes(bytes.to_vec()),
            });
            let report = detect(&Tree { dirs: vec![d] }, 3);
            assert_eq!(
                profiles_of(&report),
                vec![(".".into(), None, Confidence::Error)]
            );
        }
        for content in [
            Content::Symlink,
            Content::Unreadable("is not a regular file".into()),
        ] {
            let mut d = dir(".", &[]);
            d.files.push(File {
                name: "pyproject.toml".into(),
                content,
            });
            let report = detect(&Tree { dirs: vec![d] }, 3);
            assert_eq!(
                profiles_of(&report),
                vec![(".".into(), None, Confidence::Error)]
            );
        }
        let mut d = dir(".", &[]);
        d.files.push(File {
            name: "pubspec.yaml".into(),
            content: Content::Bytes(b"# \x96\n  sdk: flutter\n".to_vec()),
        });
        let report = detect(&Tree { dirs: vec![d] }, 3);
        assert_eq!(
            profiles_of(&report),
            vec![(".".into(), Some("flutter".into()), Confidence::Exact)]
        );
    }

    #[test]
    fn skip_reasons_follow_the_fixed_order_and_app_roots_own_their_folders() {
        let mut d = dir("a/node_modules", &[]);
        d.depth = 9;
        d.ignored = true;
        assert_eq!(skip_reason(&d, None, 3), Some(SkipReason::Fixed));
        let mut d = dir("a/b/c/d", &[]);
        d.ignored = true;
        assert_eq!(skip_reason(&d, None, 3), Some(SkipReason::Depth));
        let mut d = dir("vendor", &[]);
        d.nested_checkout = true;
        d.ignored = true;
        assert_eq!(skip_reason(&d, None, 3), Some(SkipReason::Fixed));
        let mut d = dir("link", &[]);
        d.symlink = true;
        assert_eq!(skip_reason(&d, None, 3), Some(SkipReason::Fixed));
        let app = dir(
            ".",
            &[(
                "pubspec.yaml",
                "dependencies:\n  flutter:\n    sdk: flutter\n",
            )],
        );
        assert_eq!(
            skip_reason(&dir("android", &[]), Some(&app), 3),
            Some(SkipReason::Fixed)
        );
        assert_eq!(skip_reason(&dir("server", &[]), Some(&app), 3), None);
        assert_eq!(skip_reason(&dir(".", &[]), None, 0), None);
    }

    #[test]
    fn the_rule_table_names_only_known_profiles() {
        assert_eq!(rules_digest().len(), 64);
        assert_eq!(profiles().len(), 10);
    }
}
