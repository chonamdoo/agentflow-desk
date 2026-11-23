//! Pure verification target matching rules (`verification_target_changed{paths}`).
//!
//! [`TARGET_PATHS`] is kept distinct from the full `.agent-flow/**` tree so
//! non-target metadata such as `.agent-flow/notes.md` never triggers the flag.
//! Matching is performed on casefolded paths and patterns ([`casefold`]) while
//! returned paths preserve their ledger-encoded byte forms in raw-byte order.

use af_core::paths;

use crate::glob;

/// Repository-relative globs of the verification target files.
pub const TARGET_PATHS: [&str; 2] = [".agent-flow/profiles/**", ".agent-flow/stacks.local.yaml"];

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
    let mut keyed: Vec<(Vec<u8>, String)> = changed
        .iter()
        .filter(|p| is_target(p))
        .map(|p| {
            let raw = paths::decode(p).unwrap_or_else(|| p.as_bytes().to_vec());
            (raw, p.clone())
        })
        .collect();
    keyed.sort_by(|(a, _), (b, _)| a.cmp(b));
    keyed.dedup_by(|(a, _), (b, _)| a == b);
    keyed.into_iter().map(|(_, p)| p).collect()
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
}
