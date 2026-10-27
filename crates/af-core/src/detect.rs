//! Stack detection (design §6 `stack detect`, §7.1; R15 r1 §2.3·D-P8; §20.2
//! PR 7): `detect(tree, rules) → candidates` as a pure function.
//!
//! The caller scans the working tree (IO lives outside this crate) into a
//! [`Tree`]: every directory it met with the facts the rules need (depth,
//! git-ignored, nested checkout) and, for directories it walked, the
//! manifest files the rules name. Whether a directory is walked is decided
//! here ([`skip_reason`]) so the scanner and this function agree.
//!
//! Detection is a proposal: it records nothing, and `start` (feat/1-start-ws)
//! is the only reader that turns candidates into a pin. A damaged signal
//! file is an `error` candidate, never an empty answer.
//!
//! The rules ([`RULES_REVISION`] and the tables below) are data with a
//! digest ([`rules_digest`]); the fixture corpus
//! `tests/fixtures/stack-detect/corpus.json` pins it.

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use serde::Serialize;
use serde_json::{Value, json};

use crate::ledger::{canonical, sha256_hex};

/// Bumped whenever the classification logic (not only a table) changes.
pub const RULES_REVISION: u32 = 1;

/// `policy.detect.max_depth` default (§31 D-P8, provisional) and the
/// largest value `--max-depth` accepts.
pub const DEFAULT_MAX_DEPTH: u32 = 3;
pub const MAX_DEPTH_LIMIT: u32 = 64;

/// A manifest larger than this is not read: it is an `error` signal.
pub const MAX_MANIFEST_BYTES: usize = 1 << 20;

/// Directory names never walked (dependency trees, build outputs, the kit's
/// own configuration directory). Reported as `fixed`.
pub const FIXED_DIRS: [&str; 11] = [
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
];

/// Generated host folders a cross-platform app root owns (flutter >
/// gradle, react-native > gradle — the v1 precedence applied to the
/// folders under the app root). Reported as `fixed`.
pub const OWNED_DIRS: [(&str, &[&str]); 2] = [
    (
        "flutter",
        &["android", "ios", "linux", "macos", "web", "windows"],
    ),
    ("react-native", &["android", "ios"]),
];

/// Manifest file names, and whether the rules read their bytes (`true`) or
/// only their presence (`false`).
pub const MANIFESTS: [(&str, bool); 10] = [
    ("Package.swift", false),
    ("build.gradle", true),
    ("build.gradle.kts", true),
    ("package.json", true),
    ("pom.xml", true),
    ("pubspec.yaml", true),
    ("pyproject.toml", false),
    ("settings.gradle", true),
    ("settings.gradle.kts", true),
    ("tsconfig.json", false),
];

const GRADLE_BUILD: [&str; 2] = ["build.gradle", "build.gradle.kts"];
const GRADLE_SETTINGS: [&str; 2] = ["settings.gradle", "settings.gradle.kts"];

/// `package.json` dependency keys (`dependencies` ∪ `devDependencies`).
const PACKAGE_JSON_KEYS: [(&str, &str, &str); 2] = [
    ("react-native", "react-native", "package.json:react-native"),
    ("next", "nextjs", "package.json:next"),
];

/// Gradle plugin ids (substring of a line that is not a `//` comment).
const GRADLE_PLUGINS: [(&str, &str, &str); 4] = [
    (
        "com.android.application",
        "android",
        "gradle:android-plugin",
    ),
    ("com.android.library", "android", "gradle:android-plugin"),
    ("io.ktor.plugin", "ktor", "gradle:ktor-plugin"),
    ("org.springframework.boot", "spring", "gradle:spring-boot"),
];

/// A Gradle build without any plugin above may be any of these.
const GRADLE_UNCLASSIFIED: [&str; 3] = ["android", "ktor", "spring"];

const POM_SPRING: &str = "org.springframework.boot";

/// Every profile the rules can name (all must be in the built-in catalog).
pub const PROFILES: [&str; 10] = [
    "android",
    "flutter",
    "ios",
    "ktor",
    "nextjs",
    "node",
    "python",
    "react-native",
    "spring",
    "typescript",
];

/// The rules as canonical data: the input of [`rules_digest`].
pub fn rules_value() -> Value {
    let pairs = |items: &[(&str, &str, &str)]| -> Vec<Value> {
        items
            .iter()
            .map(|(m, p, r)| json!({"match": m, "profile": p, "rule": r}))
            .collect()
    };
    json!({
        "revision": RULES_REVISION,
        "default_max_depth": DEFAULT_MAX_DEPTH,
        "max_manifest_bytes": MAX_MANIFEST_BYTES,
        "fixed_dirs": FIXED_DIRS,
        "nested_checkout": ".git",
        "owned_dirs": OWNED_DIRS.iter().map(|(p, d)| json!({"profile": p, "dirs": d})).collect::<Vec<_>>(),
        "manifests": MANIFESTS.iter().map(|(n, read)| json!({"name": n, "read": read})).collect::<Vec<_>>(),
        "decode": "utf-8 without byte order mark",
        "package_json": {
            "fields": ["dependencies", "devDependencies"],
            "keys": pairs(&PACKAGE_JSON_KEYS),
            "with_tsconfig": {"profile": "typescript", "rule": "tsconfig.json"},
            "otherwise": {"profile": "node", "rule": "package.json"},
        },
        "pubspec_yaml": {"sdk": "flutter", "profile": "flutter", "rule": "pubspec.yaml:flutter-sdk"},
        "gradle": {
            "files": GRADLE_BUILD.iter().chain(GRADLE_SETTINGS.iter()).collect::<Vec<_>>(),
            "build_root": GRADLE_SETTINGS,
            "comment": "//",
            "plugins": pairs(&GRADLE_PLUGINS),
            "unclassified": {"profiles": GRADLE_UNCLASSIFIED, "rule": "gradle:unclassified"},
        },
        "pom_xml": {"match": POM_SPRING, "profile": "spring", "rule": "pom.xml:spring-boot"},
        "pyproject_toml": {"profile": "python", "rule": "pyproject.toml"},
        "package_swift": {"profile": "ios", "rule": "Package.swift"},
        "precedence": ["react-native", "flutter"],
        "profiles": PROFILES,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dir {
    pub path: String,
    pub depth: u32,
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
    #[serde(skip_serializing_if = "Option::is_none")]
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

/// Why a directory is not walked, if it is not. The root (`.`) is always
/// walked. Order: fixed name, depth, nested checkout, git-ignored.
pub fn skip_reason(dir: &Dir, max_depth: u32) -> Option<SkipReason> {
    if dir.path == "." {
        return None;
    }
    if FIXED_DIRS.contains(&last_component(&dir.path)) {
        Some(SkipReason::Fixed)
    } else if dir.depth > max_depth {
        Some(SkipReason::Depth)
    } else if dir.nested_checkout {
        Some(SkipReason::Fixed)
    } else if dir.ignored {
        Some(SkipReason::Ignored)
    } else {
        None
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir == "." {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn parent(path: &str) -> Option<&str> {
    if path == "." {
        None
    } else {
        Some(path.rfind('/').map_or(".", |i| &path[..i]))
    }
}

/// UTF-8 text of a manifest; a byte order mark or invalid UTF-8 is damage.
fn text(bytes: &[u8]) -> Result<&str, String> {
    if bytes.starts_with(b"\xEF\xBB\xBF") {
        return Err("starts with a byte order mark".to_owned());
    }
    core::str::from_utf8(bytes).map_err(|_| "not valid UTF-8".to_owned())
}

/// The readable bytes of a read manifest: `Ok(None)` = absent or ignored.
fn bytes_of(file: Option<&File>) -> Result<Option<&[u8]>, String> {
    match file.map(|f| &f.content) {
        None | Some(Content::Ignored) => Ok(None),
        Some(Content::Bytes(b)) => Ok(Some(b)),
        Some(Content::Symlink) => Err("is a symbolic link (not followed)".to_owned()),
        Some(Content::Unreadable(why)) => Err(why.clone()),
        Some(Content::Present) => Err("was not read".to_owned()),
    }
}

fn file<'a>(dir: &'a Dir, name: &str) -> Option<&'a File> {
    dir.files.iter().find(|f| f.name == name)
}

fn present(file: Option<&File>) -> bool {
    matches!(
        file.map(|f| &f.content),
        Some(Content::Bytes(_) | Content::Present | Content::Symlink)
    )
}

/// `package.json` → the claimed (profile, rule) pairs keyed on dependencies;
/// empty = no framework key.
fn package_json(text: &str) -> Result<Vec<(&'static str, &'static str)>, String> {
    let value: Value = serde_json::from_str(text).map_err(|_| "not a JSON object".to_owned())?;
    let object = value.as_object().ok_or("not a JSON object")?;
    let mut found = Vec::new();
    for field in ["dependencies", "devDependencies"] {
        let Some(deps) = object.get(field) else {
            continue;
        };
        let deps = deps
            .as_object()
            .ok_or_else(|| format!("`{field}` is not an object"))?;
        for (key, profile, rule) in PACKAGE_JSON_KEYS {
            if deps.contains_key(key) && !found.contains(&(profile, rule)) {
                found.push((profile, rule));
            }
        }
    }
    Ok(found)
}

/// `sdk: flutter` (quotes and an inline comment are the author's choice).
fn pubspec_is_flutter(text: &str) -> bool {
    text.lines().any(|line| {
        let Some(rest) = line.trim().strip_prefix("sdk:") else {
            return false;
        };
        let mut value = rest;
        let bytes = rest.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            if *b == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
                value = &rest[..i];
                break;
            }
        }
        let value = value.trim();
        let unquoted = if value.len() >= 2
            && (value.starts_with('"') && value.ends_with('"')
                || value.starts_with('\'') && value.ends_with('\''))
        {
            &value[1..value.len() - 1]
        } else {
            value
        };
        unquoted == "flutter"
    })
}

/// Gradle plugin rules found in a build or settings file.
fn gradle_plugins(text: &str) -> Vec<(&'static str, &'static str)> {
    let mut found = Vec::new();
    for line in text.lines() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        for (id, profile, rule) in GRADLE_PLUGINS {
            if line.contains(id) && !found.contains(&(profile, rule)) {
                found.push((profile, rule));
            }
        }
    }
    found
}

/// What one root accumulates before it becomes candidates.
#[derive(Default)]
struct Root {
    claims: BTreeMap<&'static str, BTreeSet<Signal>>,
    gradle_claims: BTreeMap<&'static str, BTreeSet<Signal>>,
    gradle_files: BTreeSet<Signal>,
    damage: BTreeMap<Signal, String>,
    gradle_damage: BTreeMap<Signal, String>,
}

fn signal(path: String, rule: &str) -> Signal {
    Signal {
        path,
        rule: rule.to_owned(),
    }
}

/// The candidates and skipped entries of `tree` under the built-in rules.
pub fn detect(tree: &Tree, max_depth: u32) -> Report {
    let mut dirs: Vec<&Dir> = tree.dirs.iter().collect();
    dirs.sort_by(|a, b| (a.depth, &a.path).cmp(&(b.depth, &b.path)));
    let by_path: BTreeMap<&str, &Dir> = dirs.iter().map(|d| (d.path.as_str(), *d)).collect();

    let mut skipped: Vec<Skipped> = Vec::new();
    let mut walked: Vec<&Dir> = Vec::new();
    // Paths whose subtree is owned by an app root above them.
    let mut owned: BTreeSet<String> = BTreeSet::new();
    let under_owned = |path: &str, owned: &BTreeSet<String>| {
        owned.iter().any(|o| {
            path == o
                || path
                    .strip_prefix(o.as_str())
                    .is_some_and(|r| r.starts_with('/'))
        })
    };
    // Directories below a skipped one were never scanned; the tree may still
    // name them if the scanner was generous, so they are dropped silently.
    let mut cut: BTreeSet<String> = BTreeSet::new();

    for dir in &dirs {
        if under_owned(&dir.path, &cut) {
            continue;
        }
        if under_owned(&dir.path, &owned) {
            if owned.contains(&dir.path) {
                let reason = skip_reason(dir, max_depth).unwrap_or(SkipReason::Fixed);
                skipped.push(Skipped {
                    path: dir.path.clone(),
                    reason,
                });
            }
            cut.insert(dir.path.clone());
            continue;
        }
        if let Some(reason) = skip_reason(dir, max_depth) {
            skipped.push(Skipped {
                path: dir.path.clone(),
                reason,
            });
            cut.insert(dir.path.clone());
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
        // App roots own their generated host folders.
        let app = app_profiles(dir);
        for (profile, children) in OWNED_DIRS {
            if app.contains(&profile) {
                for child in children {
                    owned.insert(join(&dir.path, child));
                }
            }
        }
        walked.push(dir);
    }

    let mut roots: BTreeMap<String, Root> = BTreeMap::new();
    for dir in &walked {
        classify(dir, &by_path, &walked, &mut roots);
    }

    let mut candidates = Vec::new();
    for (path, mut root) in roots {
        if root.claims.contains_key("react-native") || root.claims.contains_key("flutter") {
            root.gradle_claims.clear();
            root.gradle_files.clear();
            root.gradle_damage.clear();
        }
        root.damage.append(&mut root.gradle_damage);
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
            for profile in GRADLE_UNCLASSIFIED {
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
    candidates
        .sort_by(|a, b| (root_key(&a.root), &a.profile).cmp(&(root_key(&b.root), &b.profile)));
    skipped.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));

    Report {
        candidates,
        skipped,
        detect_rules_digest: rules_digest(),
        max_depth,
    }
}

/// The app profiles (flutter, react-native) a directory claims by itself.
fn app_profiles(dir: &Dir) -> Vec<&'static str> {
    let mut out = Vec::new();
    if let Ok(Some(bytes)) = bytes_of(file(dir, "package.json"))
        && let Ok(text) = text(bytes)
        && package_json(text).is_ok_and(|found| found.iter().any(|(p, _)| *p == "react-native"))
    {
        out.push("react-native");
    }
    if let Ok(Some(bytes)) = bytes_of(file(dir, "pubspec.yaml"))
        && text(bytes).is_ok_and(pubspec_is_flutter)
    {
        out.push("flutter");
    }
    out
}

/// The Gradle build root of `dir`: the nearest walked ancestor-or-self with
/// a settings file, else `dir` itself.
fn gradle_root<'a>(dir: &'a Dir, by_path: &BTreeMap<&str, &'a Dir>, walked: &[&Dir]) -> &'a str {
    let mut at = Some(dir.path.as_str());
    while let Some(path) = at {
        if let Some(candidate) = by_path.get(path)
            && walked.iter().any(|w| w.path == path)
            && GRADLE_SETTINGS.iter().any(|s| present(file(candidate, s)))
        {
            return &candidate.path;
        }
        at = parent(path);
    }
    &dir.path
}

fn classify<'a>(
    dir: &'a Dir,
    by_path: &BTreeMap<&str, &'a Dir>,
    walked: &[&Dir],
    roots: &mut BTreeMap<String, Root>,
) {
    let path = |name: &str| join(&dir.path, name);
    let mut own = Root::default();
    let mut touched = false;
    let damage = |own: &mut Root, name: &str, rule: &str, why: String| {
        let p = path(name);
        let message = format!("{p}: {why}");
        own.damage.insert(signal(p, rule), message);
    };

    // package.json (+ tsconfig.json)
    match bytes_of(file(dir, "package.json")).and_then(|b| b.map(text).transpose()) {
        Err(why) => {
            damage(&mut own, "package.json", "package.json", why);
            touched = true;
        }
        Ok(Some(text)) => {
            touched = true;
            match package_json(text) {
                Err(why) => damage(&mut own, "package.json", "package.json", why),
                Ok(found) if !found.is_empty() => {
                    for (profile, rule) in found {
                        own.claims
                            .entry(profile)
                            .or_default()
                            .insert(signal(path("package.json"), rule));
                    }
                }
                Ok(_) => {
                    let base = signal(path("package.json"), "package.json");
                    if present(file(dir, "tsconfig.json")) {
                        let set = own.claims.entry("typescript").or_default();
                        set.insert(base);
                        set.insert(signal(path("tsconfig.json"), "tsconfig.json"));
                    } else {
                        own.claims.entry("node").or_default().insert(base);
                    }
                }
            }
        }
        Ok(None) => {}
    }

    // pubspec.yaml
    match bytes_of(file(dir, "pubspec.yaml")).and_then(|b| b.map(text).transpose()) {
        Err(why) => {
            damage(&mut own, "pubspec.yaml", "pubspec.yaml", why);
            touched = true;
        }
        Ok(Some(text)) if pubspec_is_flutter(text) => {
            touched = true;
            own.claims
                .entry("flutter")
                .or_default()
                .insert(signal(path("pubspec.yaml"), "pubspec.yaml:flutter-sdk"));
        }
        Ok(_) => {}
    }

    // pom.xml
    match bytes_of(file(dir, "pom.xml")).and_then(|b| b.map(text).transpose()) {
        Err(why) => {
            damage(&mut own, "pom.xml", "pom.xml", why);
            touched = true;
        }
        Ok(Some(text)) if text.contains(POM_SPRING) => {
            touched = true;
            own.claims
                .entry("spring")
                .or_default()
                .insert(signal(path("pom.xml"), "pom.xml:spring-boot"));
        }
        Ok(_) => {}
    }

    // Presence-only manifests.
    for (name, profile) in [("pyproject.toml", "python"), ("Package.swift", "ios")] {
        if present(file(dir, name)) {
            touched = true;
            own.claims
                .entry(profile)
                .or_default()
                .insert(signal(path(name), name));
        }
    }

    // Gradle files contribute to their build root.
    let mut gradle = Root::default();
    let mut gradle_touched = false;
    for name in GRADLE_BUILD.iter().chain(GRADLE_SETTINGS.iter()) {
        match bytes_of(file(dir, name)).and_then(|b| b.map(text).transpose()) {
            Err(why) => {
                gradle_touched = true;
                let p = path(name);
                let message = format!("{p}: {why}");
                gradle.gradle_damage.insert(signal(p, "gradle"), message);
            }
            Ok(Some(text)) => {
                gradle_touched = true;
                gradle
                    .gradle_files
                    .insert(signal(path(name), "gradle:unclassified"));
                for (profile, rule) in gradle_plugins(text) {
                    gradle
                        .gradle_claims
                        .entry(profile)
                        .or_default()
                        .insert(signal(path(name), rule));
                }
            }
            Ok(None) => {}
        }
    }

    if touched {
        let root = roots.entry(dir.path.clone()).or_default();
        for (profile, signals) in own.claims {
            root.claims.entry(profile).or_default().extend(signals);
        }
        root.damage.extend(own.damage);
    }
    if gradle_touched {
        let target = gradle_root(dir, by_path, walked).to_owned();
        let root = roots.entry(target).or_default();
        for (profile, signals) in gradle.gradle_claims {
            root.gradle_claims
                .entry(profile)
                .or_default()
                .extend(signals);
        }
        root.gradle_files.extend(gradle.gradle_files);
        root.gradle_damage.extend(gradle.gradle_damage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn dir(path: &str, files: &[(&str, &str)]) -> Dir {
        Dir {
            path: path.to_owned(),
            depth: if path == "." {
                0
            } else {
                path.split('/').count() as u32
            },
            ignored: false,
            nested_checkout: false,
            files: files
                .iter()
                .map(|(n, t)| File {
                    name: (*n).to_owned(),
                    content: if MANIFESTS.iter().any(|(m, read)| m == n && *read) {
                        Content::Bytes(t.as_bytes().to_vec())
                    } else {
                        Content::Present
                    },
                })
                .collect(),
        }
    }

    fn profiles(report: &Report) -> Vec<(String, Option<String>, Confidence)> {
        report
            .candidates
            .iter()
            .map(|c| (c.root.clone(), c.profile.clone(), c.confidence))
            .collect()
    }

    #[test]
    fn the_same_tree_gives_the_same_report_in_any_input_order() {
        let a = dir(".", &[("pyproject.toml", "")]);
        let b = dir(
            "web",
            &[("package.json", "{\"dependencies\":{\"next\":\"1\"}}")],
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
            profiles(&one),
            vec![
                (".".into(), Some("python".into()), Confidence::Exact),
                ("web".into(), Some("nextjs".into()), Confidence::Exact),
            ]
        );
    }

    #[test]
    fn every_gradle_build_without_the_android_plugin_is_never_exact_android() {
        for text in [
            "",
            "plugins { kotlin(\"jvm\") }",
            "// com.android.application\n",
        ] {
            let report = detect(
                &Tree {
                    dirs: vec![dir(".", &[("build.gradle.kts", text)])],
                },
                3,
            );
            assert!(
                !profiles(&report).contains(&(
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
    fn damage_is_an_error_candidate_never_an_empty_answer() {
        for bytes in [&b"{"[..], b"\xEF\xBB\xBF{}", b"\xff", b"[]"] {
            let mut d = dir(".", &[]);
            d.files.push(File {
                name: "package.json".into(),
                content: Content::Bytes(bytes.to_vec()),
            });
            let report = detect(&Tree { dirs: vec![d] }, 3);
            assert_eq!(
                profiles(&report),
                vec![(".".into(), None, Confidence::Error)]
            );
        }
    }

    #[test]
    fn skip_reasons_follow_the_fixed_order() {
        let mut d = dir("a/node_modules", &[]);
        d.depth = 9;
        d.ignored = true;
        assert_eq!(skip_reason(&d, 3), Some(SkipReason::Fixed));
        let mut d = dir("a/b/c/d", &[]);
        d.ignored = true;
        assert_eq!(skip_reason(&d, 3), Some(SkipReason::Depth));
        let mut d = dir("vendor", &[]);
        d.nested_checkout = true;
        d.ignored = true;
        assert_eq!(skip_reason(&d, 3), Some(SkipReason::Fixed));
        assert_eq!(skip_reason(&dir(".", &[]), 0), None);
    }

    #[test]
    fn the_rules_digest_is_stable_and_names_only_known_profiles() {
        assert_eq!(rules_digest(), rules_digest());
        assert_eq!(rules_digest().len(), 64);
        let named: BTreeSet<&str> = PACKAGE_JSON_KEYS
            .iter()
            .chain(GRADLE_PLUGINS.iter())
            .map(|(_, p, _)| *p)
            .chain(GRADLE_UNCLASSIFIED)
            .chain(OWNED_DIRS.iter().map(|(p, _)| *p))
            .chain(["typescript", "node", "flutter", "spring", "python", "ios"])
            .collect();
        assert_eq!(named, PROFILES.into_iter().collect());
    }
}
