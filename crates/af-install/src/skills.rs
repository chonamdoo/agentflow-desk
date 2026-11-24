//! The derived skill index `.agent-flow/skills/index.json` (skill-sources
//! r1 §2.1·§2.2; #95·#109·#166).
//!
//! Tiers in 1a: `kit` (extracted from the embedded assets), `project`
//! (`.agent-flow/project-skills/<name>/`) and `local`
//! (`.agent-flow/local-skills/<name>/`). Placement registers; it never
//! attaches — `attached_to` comes from declarations, which the start PR
//! resolves, so the install index always records it empty. An invalid name
//! is a conflict, not a silent omission.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::frontmatter::parse_frontmatter;

pub const INDEX: &str = ".agent-flow/skills/index.json";

const TIERS: [(&str, &str); 3] = [
    ("kit", ".agent-flow/skills"),
    ("project", ".agent-flow/project-skills"),
    ("local", ".agent-flow/local-skills"),
];

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Build the index for the skills under `leader` (`kit` names limited to
/// the embedded kit skills).
pub fn build(leader: &Path, kit_names: &[String]) -> Value {
    let mut skills = Vec::new();
    let mut conflicts = Vec::new();
    for (tier, dir) in TIERS {
        let Ok(entries) = fs::read_dir(leader.join(dir)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .filter(|n| !n.starts_with('.'))
            .collect();
        af_core::sort::ord(&mut names);
        for name in names {
            let rel = format!("{dir}/{name}");
            if tier == "kit" && !kit_names.contains(&name) {
                continue;
            }
            if !valid_name(&name) {
                conflicts.push(json!({"path": rel, "reason": "invalid_name"}));
                continue;
            }
            let skill_md = leader.join(&rel).join("SKILL.md");
            let Ok(Some(bytes)) = crate::fsutil::read_regular(&skill_md) else {
                conflicts.push(json!({"path": rel, "reason": "missing_skill_md"}));
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let description = match parse_frontmatter(&text) {
                Ok(front) => front.and_then(|f| f.get("description").map(str::to_owned)),
                Err(error) => {
                    conflicts.push(json!({"path": rel, "reason": "frontmatter", "detail": error}));
                    None
                }
            };
            skills.push(json!({
                "name": name,
                "tier": tier,
                "path": rel,
                "sha256": crate::fsutil::sha256_hex(&bytes),
                "bytes": bytes.len(),
                "description": description,
                "attached_to": [],
                "shadows": [],
            }));
        }
    }
    json!({
        "version": 1,
        "skills": skills,
        "conflicts": conflicts,
        "host_observed": "unavailable",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_rule() {
        assert!(valid_name("house-rules") && valid_name("a1"));
        assert!(!valid_name("Bad_Name") && !valid_name("") && !valid_name(&"a".repeat(65)));
    }

    /// skill-sources §16.5 13: a block list at the key's own indent was a
    /// frontmatter conflict before §16; it is the value of the key above now.
    #[test]
    fn an_unindented_block_list_in_frontmatter_is_no_conflict() {
        let leader =
            std::env::temp_dir().join(format!("af-skills-{}-blocklist", std::process::id()));
        let _ = fs::remove_dir_all(&leader);
        let dir = leader.join(".agent-flow/project-skills/blk");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: blk\ndescription: d\nrequires:\n- a\n- b\n---\n# blk\n",
        )
        .unwrap();
        let index = build(&leader, &[]);
        fs::remove_dir_all(&leader).unwrap();
        assert_eq!(index["conflicts"], json!([]));
        assert_eq!(index["skills"][0]["name"], "blk");
        assert_eq!(index["skills"][0]["description"], "d");
    }
}
