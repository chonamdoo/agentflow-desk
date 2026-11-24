//! Pure verification target matching and runner-integrity judgment rules.

pub mod grammar;
pub mod locks;
pub mod tables;

use std::collections::BTreeSet;

use af_core::ledger::{canonical, sha256_hex};
use af_core::paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use toml::Value as TomlValue;

use crate::glob;
pub use crate::judge::grammar::{GrammarCtx, argv_script_paths, grammar, normalize_repo_rel};
pub use crate::judge::locks::{pub_lock_closed, uv_lock_closed};
pub use crate::judge::tables::{
    KIT_FLOOR_KEYS, KIT_FLOOR_LOCK_FILES, KIT_FLOOR_PATHS, KIT_FLOOR_ROOT_PATHS, KeyFormat,
    UV_LOCK_REVISIONS,
};

/// Repository-relative globs of the verification target files.
pub const TARGET_PATHS: [&str; 2] = [".agent-flow/profiles/**", ".agent-flow/stacks.local.yaml"];

/// Repository-relative globs of `.agent-flow` paths always inside LinkScope.
pub const AF_PATHS: [&str; 3] = [
    ".agent-flow/**",
    ".agent-flow/profiles/**",
    ".agent-flow/stacks.local.yaml",
];

/// Git object mode for symlinks.
pub const MODE_SYMLINK: u32 = 0o120_000;

/// Git object mode for submodule gitlinks.
pub const MODE_GITLINK: u32 = 0o160_000;

/// Non-ASCII characters whose Unicode full case folding is pure ASCII.
pub const ASCII_CASEFOLD: [(char, &str); 11] = [
    ('\u{00DF}', "ss"),
    ('\u{017F}', "s"),
    ('\u{1E9E}', "ss"),
    ('\u{212A}', "k"),
    ('\u{FB00}', "ff"),
    ('\u{FB01}', "fi"),
    ('\u{FB02}', "fl"),
    ('\u{FB03}', "ffi"),
    ('\u{FB04}', "ffl"),
    ('\u{FB05}', "st"),
    ('\u{FB06}', "st"),
];

/// Pinned specification version and computed digest of the judge rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgeRulesSpec {
    pub version: u64,
    pub digest: &'static str,
}

/// Active judge-rules version marker written into new run bundles.
pub const JUDGE_RULES: JudgeRulesSpec = JudgeRulesSpec {
    version: 1,
    digest: "789eb4b2fbbf4f2e66cca21e4ccd257034863659c260f69a08ee72f7c8ca1057",
};

/// Locale-independent Unicode case folding for ASCII target matching.
#[must_use]
pub fn casefold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c.to_ascii_lowercase());
        } else if let Some((_, folded)) = ASCII_CASEFOLD.iter().find(|(ch, _)| *ch == c) {
            out.push_str(folded);
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// Parse an octal git mode string such as `"100644"` or `"120000"`.
#[must_use]
pub fn parse_git_mode(raw: &str) -> Option<u32> {
    if raw.is_empty() || raw.len() > 6 || !raw.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return None;
    }
    u32::from_str_radix(raw, 8).ok()
}

/// Whether `mode` is a git symlink (`120000`) or submodule gitlink (`160000`).
#[must_use]
pub fn is_link(mode: u32) -> bool {
    matches!(mode, MODE_SYMLINK | MODE_GITLINK)
}

fn encode_root(root: &str) -> String {
    paths::encode(root.trim_matches('/').as_bytes())
}

/// Whether `path` lies inside `.agent-flow/**` or under any stack `root`/`provision_root`.
#[must_use]
pub fn in_link_scope(path: &str, roots: &[&str]) -> bool {
    let folded_path = casefold(path);
    if AF_PATHS
        .iter()
        .any(|pat| glob::matches(&casefold(pat), &folded_path))
    {
        return true;
    }
    for root in roots {
        let encoded = encode_root(root);
        if encoded.is_empty() || encoded == "." {
            return true;
        }
        let folded_root = casefold(&encoded);
        if folded_path == folded_root
            || folded_path
                .strip_prefix(&folded_root)
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return true;
        }
    }
    false
}

/// Whether `path` matches one of [`TARGET_PATHS`] after case folding.
#[must_use]
pub fn is_target(path: &str) -> bool {
    let folded_path = casefold(path);
    TARGET_PATHS
        .iter()
        .any(|pattern| glob::matches(&casefold(pattern), &folded_path))
}

/// Verification target paths among `changed`, ordered and deduplicated by raw bytes.
#[must_use]
pub fn target_changed(changed: &[String]) -> Vec<String> {
    sort_raw_unique(changed.iter().filter(|p| is_target(p)).cloned())
}

fn sort_raw_unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut keyed: Vec<(Vec<u8>, String)> = items
        .into_iter()
        .map(|p| {
            let raw = paths::decode(&p).unwrap_or_else(|| p.as_bytes().to_vec());
            (raw, p)
        })
        .collect();
    af_core::sort::by(&mut keyed, &mut |(a, _), (b, _)| a.cmp(b));
    keyed.dedup_by(|(a, _), (b, _)| a == b);
    keyed.into_iter().map(|(_, p)| p).collect()
}

/// Stack inputs required to derive one stack's [`JudgeRules`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackRules {
    pub root: String,
    pub provision_root: String,
    pub test_config_paths: Vec<String>,
    pub judge_inputs: Vec<String>,
    pub packages: Vec<String>,
    pub gates: Vec<Vec<String>>,
}

/// Key-level comparison rule for a parsed manifest file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRule {
    pub file: String,
    pub format: KeyFormat,
    pub keys: Vec<Vec<String>>,
}

/// Compiled casefolded judgment rules for one pinned stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JudgeRules {
    pub paths: Vec<String>,
    pub keys: Vec<KeyRule>,
    pub lock_files: Vec<String>,
}

/// Git diff entry status used by [`judged`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    Added,
    Modified,
    Deleted,
    TypeChanged,
}

/// One diff entry supplied to [`judged`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffEntry {
    pub path: String,
    pub status: EntryStatus,
    pub base_mode: Option<u32>,
    pub head_mode: Option<u32>,
}

fn anchored_under_root(root: &str, rel_pattern: &str) -> String {
    let encoded_root = encode_root(root);
    if encoded_root.is_empty() || encoded_root == "." {
        casefold(rel_pattern)
    } else {
        casefold(&format!("{encoded_root}/{rel_pattern}"))
    }
}

/// Derive casefolded [`JudgeRules`] purely from `stack`.
#[must_use]
pub fn rules(stack: &StackRules) -> JudgeRules {
    let mut path_set = BTreeSet::new();
    for pat in KIT_FLOOR_PATHS {
        path_set.insert(casefold(pat));
    }
    for pat in KIT_FLOOR_ROOT_PATHS {
        path_set.insert(anchored_under_root(&stack.root, pat));
    }
    for pkg in &stack.packages {
        let top = pkg.split('.').next().unwrap_or(pkg.as_str());
        if top.is_empty() || top.contains('/') || top == ".." {
            continue;
        }
        path_set.insert(anchored_under_root(&stack.root, &format!("{top}/**")));
        path_set.insert(anchored_under_root(&stack.root, &format!("{top}.py")));
    }
    for pat in &stack.test_config_paths {
        path_set.insert(casefold(pat));
    }
    for pat in &stack.judge_inputs {
        path_set.insert(casefold(pat));
    }
    for script in argv_script_paths(&stack.root, &stack.gates) {
        path_set.insert(casefold(&script));
    }
    let lock_files: Vec<String> = KIT_FLOOR_LOCK_FILES.iter().map(|p| casefold(p)).collect();
    let keys: Vec<KeyRule> = KIT_FLOOR_KEYS
        .iter()
        .map(|k| KeyRule {
            file: casefold(k.file),
            format: k.format,
            keys: k
                .keys
                .iter()
                .map(|path| path.iter().map(|s| (*s).to_owned()).collect())
                .collect(),
        })
        .collect();
    JudgeRules {
        paths: path_set.into_iter().collect(),
        keys,
        lock_files,
    }
}

enum KeyDoc {
    Json(Value),
    Yaml(Value),
    Toml(TomlValue),
}

impl PartialEq for KeyDoc {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Json(a), Self::Json(b)) | (Self::Yaml(a), Self::Yaml(b)) => a == b,
            (Self::Toml(a), Self::Toml(b)) => a == b,
            _ => false,
        }
    }
}

fn parse_key_doc(format: KeyFormat, bytes: &[u8]) -> Option<KeyDoc> {
    match format {
        KeyFormat::Json => serde_json::from_slice(bytes).ok().map(KeyDoc::Json),
        KeyFormat::Yaml => locks::parse_strict_yaml(bytes).ok().map(KeyDoc::Yaml),
        KeyFormat::Toml => {
            let text = std::str::from_utf8(bytes).ok()?;
            toml::from_str::<TomlValue>(text).ok().map(KeyDoc::Toml)
        }
    }
}

fn json_at<'a>(val: &'a Value, path: &[String]) -> Option<&'a Value> {
    let mut cur = val;
    for seg in path {
        cur = cur.as_object()?.get(seg)?;
    }
    Some(cur)
}

fn toml_at<'a>(val: &'a TomlValue, path: &[String]) -> Option<&'a TomlValue> {
    let mut cur = val;
    for seg in path {
        cur = cur.as_table()?.get(seg)?;
    }
    Some(cur)
}

fn key_differs(base: &KeyDoc, head: &KeyDoc, path: &[String]) -> bool {
    match (base, head) {
        (KeyDoc::Json(a), KeyDoc::Json(b)) | (KeyDoc::Yaml(a), KeyDoc::Yaml(b)) => {
            json_at(a, path) != json_at(b, path)
        }
        (KeyDoc::Toml(a), KeyDoc::Toml(b)) => toml_at(a, path) != toml_at(b, path),
        _ => true,
    }
}

/// Whether `entry` touches a runner judgment input under `rules`.
#[must_use]
pub fn judged(
    entry: &DiffEntry,
    rules: &JudgeRules,
    base_blob: Option<&[u8]>,
    head_blob: Option<&[u8]>,
) -> bool {
    let folded = casefold(&entry.path);
    if rules.paths.iter().any(|p| glob::matches(p, &folded))
        || rules.lock_files.iter().any(|p| glob::matches(p, &folded))
    {
        return true;
    }
    for kr in &rules.keys {
        if !glob::matches(&kr.file, &folded) {
            continue;
        }
        if matches!(
            entry.status,
            EntryStatus::Added | EntryStatus::Deleted | EntryStatus::TypeChanged
        ) {
            return true;
        }
        if entry.base_mode != entry.head_mode
            || entry.base_mode.is_some_and(is_link)
            || entry.head_mode.is_some_and(is_link)
        {
            return true;
        }
        let (Some(base_bytes), Some(head_bytes)) = (base_blob, head_blob) else {
            return true;
        };
        let (Some(base_doc), Some(head_doc)) = (
            parse_key_doc(kr.format, base_bytes),
            parse_key_doc(kr.format, head_bytes),
        ) else {
            return true;
        };
        if kr
            .keys
            .iter()
            .any(|kp| key_differs(&base_doc, &head_doc, kp))
        {
            return true;
        }
    }
    false
}

/// A diff entry paired with optional base and head file blobs.
pub type DiffItem<'a> = (&'a DiffEntry, Option<&'a [u8]>, Option<&'a [u8]>);

/// Compute `runner_tampered.paths` as the raw-byte-sorted unique union of
/// judged diff entries, symmetric diff link entries (R-S1), and HEAD-tree
/// links inside `LinkScope`.
#[must_use]
pub fn runner_tampered(
    diff: &[DiffItem<'_>],
    head_links: &[&str],
    stack_rules: &[JudgeRules],
    link_roots: &[&str],
) -> Vec<String> {
    let mut found = Vec::new();
    for (entry, base_blob, head_blob) in diff {
        let link_change =
            entry.base_mode.is_some_and(is_link) || entry.head_mode.is_some_and(is_link);
        let is_judged = stack_rules
            .iter()
            .any(|r| judged(entry, r, *base_blob, *head_blob));
        if link_change || is_judged {
            found.push(entry.path.clone());
        }
    }
    for path in head_links {
        if in_link_scope(path, link_roots) {
            found.push((*path).to_owned());
        }
    }
    sort_raw_unique(found)
}

/// Canonical JSON bytes written to `bundle/af-judge-rules.json`.
#[must_use]
pub fn judge_rules_bytes() -> Vec<u8> {
    canonical(&json!({
        "version": JUDGE_RULES.version,
        "digest": JUDGE_RULES.digest,
    }))
}

/// SHA-256 hex digest recorded in `bundle.pinned.graph.prompts["af-judge-rules.json"]`.
#[must_use]
pub fn judge_rules_ledger_digest() -> String {
    sha256_hex(&judge_rules_bytes())
}

#[derive(Deserialize)]
struct GoldenBundle {
    casefold: Vec<CasefoldCase>,
    target_changed: Vec<TargetCase>,
    in_link_scope: Vec<LinkScopeCase>,
    grammar: Vec<GrammarCase>,
    uv_lock: Vec<TomlCase>,
    pub_lock: Vec<YamlCase>,
    judged: Vec<JudgedCase>,
}

#[derive(Deserialize)]
struct CasefoldCase {
    input: String,
}

#[derive(Deserialize)]
struct TargetCase {
    changed: Vec<String>,
}

#[derive(Deserialize)]
struct LinkScopeCase {
    path: String,
    roots: Vec<String>,
}

#[derive(Deserialize)]
struct GrammarCase {
    argv: Vec<String>,
    test_paths: Vec<String>,
}

#[derive(Deserialize)]
struct TomlCase {
    toml: String,
}

#[derive(Deserialize)]
struct YamlCase {
    yaml: String,
}

#[derive(Deserialize)]
struct JudgedCase {
    stack: StackRules,
    path: String,
    status: EntryStatus,
    base_mode: Option<String>,
    head_mode: Option<String>,
    base_text: Option<String>,
    head_text: Option<String>,
}

/// Evaluate every golden vector using the active judge implementation.
#[must_use]
pub fn evaluate_golden() -> Value {
    let raw: GoldenBundle =
        serde_json::from_str(include_str!("judge/golden.json")).expect("valid golden.json");
    let casefold_out: Vec<String> = raw.casefold.iter().map(|c| casefold(&c.input)).collect();
    let target_out: Vec<Vec<String>> = raw
        .target_changed
        .iter()
        .map(|c| target_changed(&c.changed))
        .collect();
    let link_scope_out: Vec<bool> = raw
        .in_link_scope
        .iter()
        .map(|c| {
            let roots: Vec<&str> = c.roots.iter().map(String::as_str).collect();
            in_link_scope(&c.path, &roots)
        })
        .collect();
    let grammar_out: Vec<bool> = raw
        .grammar
        .iter()
        .map(|c| {
            grammar(
                &c.argv,
                &GrammarCtx {
                    test_paths: c.test_paths.clone(),
                },
            )
            .is_ok()
        })
        .collect();
    let uv_out: Vec<bool> = raw
        .uv_lock
        .iter()
        .map(|c| uv_lock_closed(c.toml.as_bytes()).is_ok())
        .collect();
    let pub_out: Vec<bool> = raw
        .pub_lock
        .iter()
        .map(|c| pub_lock_closed(c.yaml.as_bytes()).is_ok())
        .collect();
    let judged_out: Vec<bool> = raw
        .judged
        .iter()
        .map(|c| {
            let compiled = rules(&c.stack);
            let entry = DiffEntry {
                path: c.path.clone(),
                status: c.status,
                base_mode: c.base_mode.as_deref().and_then(parse_git_mode),
                head_mode: c.head_mode.as_deref().and_then(parse_git_mode),
            };
            judged(
                &entry,
                &compiled,
                c.base_text.as_deref().map(str::as_bytes),
                c.head_text.as_deref().map(str::as_bytes),
            )
        })
        .collect();
    json!({
        "casefold": casefold_out,
        "target_changed": target_out,
        "in_link_scope": link_scope_out,
        "grammar": grammar_out,
        "uv_lock": uv_out,
        "pub_lock": pub_out,
        "judged": judged_out,
    })
}

/// Compute `sha256(JCS({tables, golden}))` for a supplied golden evaluation value.
#[must_use]
pub fn rules_digest_for(golden: &Value) -> String {
    let doc = json!({
        "tables": tables::tables_json(),
        "golden": golden,
    });
    sha256_hex(&canonical(&doc))
}

/// Compute `sha256(JCS({tables, golden}))` over the active tables and evaluated golden vectors.
#[must_use]
pub fn rules_digest() -> String {
    rules_digest_for(&evaluate_golden())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| (*i).to_owned()).collect()
    }

    #[test]
    fn profiles_and_the_local_stack_declaration_are_targets() {
        for path in [
            ".agent-flow/profiles/fixture.yaml",
            ".agent-flow/profiles/sub/dir/x.yml",
            ".agent-flow/stacks.local.yaml",
        ] {
            assert!(is_target(path), "{path}");
        }
    }

    #[test]
    fn other_agent_flow_files_and_lookalikes_are_not_targets() {
        for path in [
            ".agent-flow/notes.md",
            ".agent-flow/spec.md",
            ".agent-flow/team.yaml",
            ".agent-flow/profiles-x/a.yaml",
            ".agent-flow/profilesx",
            ".agent-flow/stacks.local.yaml.bak",
            ".agent-flow/stacks.yaml",
            "sub/.agent-flow/profiles/a.yaml",
            "docs/.agent-flow/stacks.local.yaml",
            "profiles/a.yaml",
            ".agent-\u{FB02}ow/notes.md",
            ".agent-flow/pro\u{FB01}les-x/a.yaml",
            "",
        ] {
            assert!(!is_target(path), "{path}");
        }
    }

    #[test]
    fn the_match_is_casefolded() {
        for path in [
            ".Agent-Flow/PROFILES/Other.yaml",
            ".AGENT-FLOW/Stacks.Local.YAML",
            ".agent-flow/profiles/\u{212A}.yaml",
            ".agent-flow/stac\u{212A}s.local.yaml",
            ".agent-\u{FB02}ow/profiles/a.yaml",
            ".agent-flow/pro\u{FB01}les/a.yaml",
            ".agent-flow/\u{FB06}acks.local.yaml",
            ".agent-flow/\u{FB05}acks.local.yaml",
            ".agent-flow/profiles/\u{FB00}.yaml",
            ".agent-flow/profiles/\u{FB03}.yaml",
            ".agent-flow/profiles/\u{FB04}.yaml",
            ".agent-flow/profiles/\u{00DF}.yaml",
            ".agent-flow/profiles/\u{1E9E}.yaml",
            ".agent-flow/\u{017F}tacks.local.yaml",
        ] {
            assert!(is_target(path), "{path}");
        }
        assert!(!is_target(".Agent-Flow/PROFILES-X/a.yaml"));
        assert_eq!(casefold("Straße"), "strasse");
        assert_eq!(casefold("GROẞE"), "grosse");
        assert_eq!(casefold("\u{017F}"), "s");
        assert_eq!(casefold("\u{212A}"), "k");
        assert_eq!(
            casefold("\u{FB00}\u{FB01}\u{FB02}\u{FB03}\u{FB04}\u{FB05}\u{FB06}"),
            "fffiflffifflstst"
        );
    }

    #[test]
    fn target_changed_keeps_original_bytes_in_raw_byte_order_without_duplicates() {
        let changed = s(&[
            "src/lib.rs",
            ".agent-flow/profiles/%FF.yaml",
            ".agent-flow/stacks.local.yaml",
            ".Agent-Flow/profiles/B.yaml",
            ".agent-flow/profiles/a.yaml",
            ".agent-flow/profiles/%25.yaml",
            ".agent-flow/profiles/a.yaml",
            ".agent-flow/profiles/%FE.yaml",
            ".agent-flow/notes.md",
            ".agent-flow/profiles-x/a.yaml",
        ]);
        assert_eq!(
            target_changed(&changed),
            s(&[
                ".Agent-Flow/profiles/B.yaml",
                ".agent-flow/profiles/%25.yaml",
                ".agent-flow/profiles/a.yaml",
                ".agent-flow/profiles/%FE.yaml",
                ".agent-flow/profiles/%FF.yaml",
                ".agent-flow/stacks.local.yaml",
            ])
        );
        assert!(target_changed(&s(&["src/lib.rs", ".agent-flow/notes.md"])).is_empty());
        assert!(target_changed(&[]).is_empty());
    }

    #[test]
    fn target_paths_are_their_own_set() {
        assert!(TARGET_PATHS.iter().all(|p| *p != ".agent-flow/**"));
        assert_eq!(TARGET_PATHS.len(), 2);
    }

    #[test]
    fn symmetric_rs1_and_tree_level_link_checks_are_independent() {
        let compiled = rules(&StackRules {
            root: "svc".to_owned(),
            provision_root: "svc".to_owned(),
            ..Default::default()
        });
        let head_links = ["svc/tests/linked"];
        let tree_only =
            runner_tampered(&[], &head_links, std::slice::from_ref(&compiled), &["svc"]);
        assert_eq!(tree_only, vec!["svc/tests/linked"]);

        let link_entry = DiffEntry {
            path: "shared/link".to_owned(),
            status: EntryStatus::Deleted,
            base_mode: Some(MODE_SYMLINK),
            head_mode: None,
        };
        let rs1_only = runner_tampered(
            &[(&link_entry, None, None)],
            &[],
            std::slice::from_ref(&compiled),
            &["svc"],
        );
        assert_eq!(rs1_only, vec!["shared/link"]);

        assert!(runner_tampered(&[], &["docs/link"], &[compiled], &["svc"]).is_empty());
    }

    #[test]
    fn uv_and_pub_schemas_reject_duplicate_keys_and_non_registry_sources() {
        assert!(uv_lock_closed(b"version = 1\nrevision = 3\na = 1\na = 2\n").is_err());
        assert!(pub_lock_closed(b"packages:\n  a:\n    source: git\n").is_err());
        assert!(pub_lock_closed(b"packages:\n  a:\n    source: hosted\n    description:\n      url: \"https://pub.dev\"\n  a:\n    source: hosted\n    description:\n      url: \"https://pub.dev\"\n").is_err());
    }

    #[test]
    fn grammar_covers_single_token_mutations() {
        let ctx = GrammarCtx {
            test_paths: s(&["tests/**"]),
        };
        assert!(grammar(&s(&["pytest", "-q", "--tb=short", "--maxfail=1"]), &ctx).is_ok());
        assert!(grammar(&s(&["pytest", "-q", "-p", "no:cacheprovider"]), &ctx).is_ok());
        assert!(grammar(&s(&["pytest", "-q", "--", "tests/test_a.py"]), &ctx).is_err());
        assert!(grammar(&s(&["pytest", "-q", "../tests/test_a.py"]), &ctx).is_err());
        assert!(grammar(&s(&["pytest", "-q", "/tmp/test_a.py"]), &ctx).is_err());
        assert!(grammar(&s(&["pytest", "-q", "-k", "-foo"]), &ctx).is_err());
        assert!(grammar(&s(&["pytest", "-pno:cacheprovider"]), &ctx).is_err());
        assert!(grammar(&s(&["./gradlew", "-x", ":app:lint", "test"]), &ctx).is_ok());
        assert!(grammar(&s(&["./gradlew", "-x", "test"]), &ctx).is_err());
        assert!(grammar(&s(&["gradle", "-c", "settings.gradle", "test"]), &ctx).is_err());
        assert!(grammar(&s(&["cargo", "fmt", "--check"]), &ctx).is_ok());
        assert!(grammar(&s(&["cargo", "fmt", "--all"]), &ctx).is_err());
        assert!(
            grammar(
                &s(&["cargo", "clippy", "--all-targets", "--", "-D", "warnings"]),
                &ctx
            )
            .is_ok()
        );
        assert!(grammar(&s(&["cargo", "test", "--", "filter"]), &ctx).is_err());
    }
}
