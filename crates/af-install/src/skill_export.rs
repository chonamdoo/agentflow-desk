//! The prompt-only derived copy of a skill for a host's skill root (design
//! §11 R14 host 사본, §8.2 `skill_links[]`; skill-sources r1 §4.1 K-S8;
//! §32.x `feat/1b-skill-apply`).
//!
//! The copy is a deterministic function of the canonical SKILL.md: the
//! frontmatter keeps only `name` (the skill name), `description` (a string
//! scalar, or a fixed sentence), the explicit-invocation flag (always true —
//! `disable-model-invocation` for Claude, Codex and Pi, `disableModelInvocation`
//! for OMP) and `user-invocable` when it is `true|false`; every other key —
//! `hooks`, `allowed-tools`, `context`, `agent`, `paths`, unknown ones — is
//! removed and named in `stripped`. A Claude shell substitution `` !`cmd` ``
//! in the body is made plain text. What cannot be made prompt-only (an
//! unreadable frontmatter, a multi-line `` ```! `` block) is not exported
//! (W-S6); the render injects the skill the same either way.

use crate::frontmatter::parse_frontmatter;

/// The machine-local skill root of each host (Pi shares Codex's, D-S10).
pub const ROOTS: [(&str, &str); 4] = [
    ("claude", ".claude/skills"),
    ("codex", ".agents/skills"),
    ("omp", ".omp/skills"),
    ("pi", ".agents/skills"),
];

/// The skill root of `host`.
pub fn root_of(host: &str) -> Option<&'static str> {
    ROOTS.iter().find(|(h, _)| *h == host).map(|(_, r)| *r)
}

/// The Codex invocation policy file of an exported skill (#354).
pub const POLICY_FILE: &str = "agents/openai.yaml";
/// The policy agent-flow writes when the skill has none.
pub const DEFAULT_POLICY: &[u8] = b"policy:\n  allow_implicit_invocation: false\n";

const SUBSTITUTION: &str = "!`…` shell substitution";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Derived {
    pub bytes: Vec<u8>,
    pub stripped: Vec<String>,
}

/// The derived SKILL.md of `name` for a host (`omp` picks the OMP flag key),
/// or why it cannot be exported (W-S6).
pub fn derive(name: &str, skill_md: &[u8], omp: bool) -> Result<Derived, String> {
    let text = std::str::from_utf8(skill_md).map_err(|_| "SKILL.md is not UTF-8".to_owned())?;
    let front =
        parse_frontmatter(text).map_err(|e| format!("the frontmatter does not read ({e})"))?;
    let body = match &front {
        None => text,
        Some(_) => {
            // After the closing `---` / `...` line.
            let mut offset = 0;
            let mut closed = None;
            for (i, line) in text.split_inclusive('\n').enumerate() {
                let bare = line.trim_end_matches(['\n', '\r']);
                if i > 0 && (bare == "---" || bare == "...") {
                    closed = Some(offset + line.len());
                    break;
                }
                offset += line.len();
            }
            &text[closed.ok_or("the frontmatter is not closed")?..]
        }
    };
    if body
        .lines()
        .any(|l| l.trim_start().starts_with("```!") || l.trim_start().starts_with("~~~!"))
    {
        return Err("a multi-line ```! shell block".to_owned());
    }
    let mut stripped: Vec<String> = Vec::new();
    let (mut description, mut user_invocable) = (None, None);
    if let Some(front) = &front {
        for key in front.keys() {
            match key {
                "name" | "disable-model-invocation" | "disableModelInvocation" => {}
                "description" if front.get("description").is_some() => {
                    description = front.get("description").map(str::to_owned);
                }
                "user-invocable" if matches!(front.get(key), Some("true" | "false")) => {
                    user_invocable = front.get(key).map(str::to_owned);
                }
                other => stripped.push(other.to_owned()),
            }
        }
    }
    let plain = body.replace("!`", "`");
    if plain != body {
        stripped.push(SUBSTITUTION.to_owned());
    }
    stripped.sort();
    let description = description
        .unwrap_or_else(|| format!("agent-flow skill {name} (explicit invocation only)"));
    let flag = if omp {
        "disableModelInvocation"
    } else {
        "disable-model-invocation"
    };
    let mut out = format!(
        "---\nname: {name}\ndescription: {}\n{flag}: true\n",
        serde_json::to_string(&description).expect("string")
    );
    if let Some(v) = user_invocable {
        out.push_str(&format!("user-invocable: {v}\n"));
    }
    out.push_str("---\n");
    out.push_str(&plain);
    Ok(Derived {
        bytes: out.into_bytes(),
        stripped,
    })
}

/// The policy file the Codex copy carries: the skill's own when it keeps
/// the skill explicit-only (kept byte for byte), else agent-flow's default;
/// a team policy that allows implicit invocation (or that cannot be read)
/// means no agent-flow export (W-S4, #354).
pub fn codex_policy(own: Option<&[u8]>) -> Result<Vec<u8>, String> {
    let Some(bytes) = own else {
        return Ok(DEFAULT_POLICY.to_vec());
    };
    let text = std::str::from_utf8(bytes).map_err(|_| {
        format!("{POLICY_FILE} is not UTF-8 (implicit invocation cannot be ruled out)")
    })?;
    let values: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            let l = l.split(" #").next().unwrap_or(l).trim();
            l.strip_prefix("allow_implicit_invocation:").map(str::trim)
        })
        .collect();
    match values.as_slice() {
        ["false"] => Ok(bytes.to_vec()),
        ["true"] => Err(format!(
            "the team policy {POLICY_FILE} allows implicit invocation; no agent-flow copy (the render still injects it)"
        )),
        _ => Err(format!(
            "{POLICY_FILE} does not say allow_implicit_invocation: false; no agent-flow copy (the render still injects it)"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_derivation_keeps_the_allowlist_only() {
        let md = b"---\nname: other\ndescription: d\nallowed-tools: Bash\nhooks:\n  a: b\nuser-invocable: true\ndisable-model-invocation: false\n---\nRun !`ls` now.\n";
        let d = derive("x", md, false).unwrap();
        assert_eq!(
            String::from_utf8(d.bytes).unwrap(),
            "---\nname: x\ndescription: \"d\"\ndisable-model-invocation: true\nuser-invocable: true\n---\nRun `ls` now.\n"
        );
        assert_eq!(d.stripped, vec![SUBSTITUTION, "allowed-tools", "hooks"]);
        let omp = derive("x", md, true).unwrap();
        assert!(
            String::from_utf8(omp.bytes)
                .unwrap()
                .contains("\ndisableModelInvocation: true\n")
        );
    }

    #[test]
    fn no_frontmatter_gets_one_and_the_body_is_kept() {
        let d = derive("x", b"# Body\n", false).unwrap();
        assert_eq!(
            String::from_utf8(d.bytes).unwrap(),
            "---\nname: x\ndescription: \"agent-flow skill x (explicit invocation only)\"\ndisable-model-invocation: true\n---\n# Body\n"
        );
        assert!(d.stripped.is_empty());
    }

    #[test]
    fn what_cannot_be_made_prompt_only_is_not_exported() {
        assert!(derive("x", b"---\nname: x\n", false).is_err());
        assert!(derive("x", b"# a\n```!\nls\n```\n", false).is_err());
    }

    #[test]
    fn the_codex_policy_is_kept_only_when_explicit() {
        assert_eq!(codex_policy(None).unwrap(), DEFAULT_POLICY);
        let own = b"policy:\n  allow_implicit_invocation: false\n";
        assert_eq!(codex_policy(Some(own)).unwrap(), own);
        assert!(codex_policy(Some(b"policy:\n  allow_implicit_invocation: true\n")).is_err());
        assert!(codex_policy(Some(b"interface: {}\n")).is_err());
    }
}
