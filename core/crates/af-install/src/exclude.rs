//! `<common>/info/exclude` management (design §16, skill-sources r1 D-S2,
//! #22·#270·#20; §32.6 v2.10.4).
//!
//! The installer owns one block of root-anchored patterns: the six
//! `.agent-flow/` patterns (everything ignored except the files a team
//! tracks) and the host files it creates. The block is rewritten whole and
//! always carries all six patterns in order (a negation is never dropped
//! because a user line elsewhere looks the same — git's last match wins).
//! User lines are kept byte for byte (CRLF and non-UTF-8 included); a host
//! pattern the user already carries is not added again; the tracked
//! `.gitignore` is never written. A block whose end marker is missing is
//! damage, not an empty block.

pub const BEGIN: &str = "# >>> agent-flow (managed by `af install`; edit outside this block)";
pub const END: &str = "# <<< agent-flow";

/// The six `.agent-flow/` patterns (skill-sources r1 D-S2).
pub const AGENT_FLOW_PATTERNS: [&str; 6] = [
    "/.agent-flow/*",
    "!/.agent-flow/team.yaml",
    "!/.agent-flow/spec.md",
    "!/.agent-flow/compositions/",
    "!/.agent-flow/node-types/",
    "!/.agent-flow/project-skills/",
];

/// The paths a team tracks under `.agent-flow/` (checked after a rewrite).
pub const TRACKABLE: [&str; 5] = [
    ".agent-flow/team.yaml",
    ".agent-flow/spec.md",
    ".agent-flow/compositions/x",
    ".agent-flow/node-types/x",
    ".agent-flow/project-skills/x/SKILL.md",
];

fn trimmed(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Rewrite `existing` (the exclude file bytes) with the managed block;
/// `host_patterns` are the host files this install created.
pub fn rewrite(existing: &[u8], host_patterns: &[&str]) -> Result<Vec<u8>, String> {
    let mut user: Vec<&[u8]> = Vec::new();
    let mut inside = false;
    let body = existing.strip_suffix(b"\n").unwrap_or(existing);
    if !existing.is_empty() {
        for line in body.split(|b| *b == b'\n') {
            let bare = trimmed(line);
            if bare == BEGIN.as_bytes() {
                if inside {
                    return Err("info/exclude: nested agent-flow block".to_owned());
                }
                inside = true;
            } else if bare == END.as_bytes() {
                if !inside {
                    return Err(
                        "info/exclude: agent-flow end marker without its begin marker".to_owned(),
                    );
                }
                inside = false;
            } else if !inside {
                user.push(line);
            }
        }
    }
    if inside {
        return Err("info/exclude: the agent-flow block has no end marker (damaged)".to_owned());
    }
    while user.last().is_some_and(|l| trimmed(l).is_empty()) {
        user.pop();
    }
    let carried = |pattern: &str| {
        user.iter()
            .any(|l| trimmed(l).trim_ascii() == pattern.as_bytes())
    };
    let mut out = Vec::new();
    for line in &user {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    if !user.is_empty() {
        out.push(b'\n');
    }
    out.extend_from_slice(BEGIN.as_bytes());
    out.push(b'\n');
    for pattern in AGENT_FLOW_PATTERNS {
        out.extend_from_slice(pattern.as_bytes());
        out.push(b'\n');
    }
    for pattern in host_patterns {
        if !carried(pattern) {
            out.extend_from_slice(pattern.as_bytes());
            out.push(b'\n');
        }
    }
    out.extend_from_slice(END.as_bytes());
    out.push(b'\n');
    Ok(out)
}

/// `existing` without the managed block (uninstall, §32.x
/// feat/1b-uninstall-v1): the user lines byte for byte, the blank separator
/// lines `rewrite` put before the block dropped. `None` when there is no
/// block; a damaged block is an error, never guessed at.
pub fn remove_block(existing: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let body = existing.strip_suffix(b"\n").unwrap_or(existing);
    if existing.is_empty() {
        return Ok(None);
    }
    let mut user: Vec<&[u8]> = Vec::new();
    let mut inside = false;
    let mut found = false;
    for line in body.split(|b| *b == b'\n') {
        let bare = trimmed(line);
        if bare == BEGIN.as_bytes() {
            if inside {
                return Err("info/exclude: nested agent-flow block".to_owned());
            }
            inside = true;
            found = true;
        } else if bare == END.as_bytes() {
            if !inside {
                return Err(
                    "info/exclude: agent-flow end marker without its begin marker".to_owned(),
                );
            }
            inside = false;
        } else if !inside {
            user.push(line);
        }
    }
    if inside {
        return Err("info/exclude: the agent-flow block has no end marker (damaged)".to_owned());
    }
    if !found {
        return Ok(None);
    }
    while user.last().is_some_and(|l| trimmed(l).is_empty()) {
        user.pop();
    }
    let mut out = Vec::new();
    for line in &user {
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOSTS: [&str; 2] = ["/.claude/settings.local.json", "/.claude/skills/agent-flow"];

    #[test]
    fn rewrite_is_idempotent_keeps_user_bytes_and_all_negations() {
        let start = b"# user\r\n*.tmp\n\xff\xfe raw\n!/.agent-flow/team.yaml\n/.claude/settings.local.json\n";
        let once = rewrite(start, &HOSTS).unwrap();
        let twice = rewrite(&once, &HOSTS).unwrap();
        assert_eq!(once, twice);
        assert!(once.starts_with(start));
        let text = String::from_utf8_lossy(&once);
        assert_eq!(text.matches("/.claude/settings.local.json").count(), 1);
        assert_eq!(text.matches("!/.agent-flow/team.yaml").count(), 2);
    }

    #[test]
    fn remove_block_restores_the_user_lines() {
        let start = b"# user\r\n*.tmp\n\xff\xfe raw\n";
        let installed = rewrite(start, &HOSTS).unwrap();
        assert_eq!(remove_block(&installed).unwrap().unwrap(), start);
        assert_eq!(remove_block(start).unwrap(), None);
        assert_eq!(
            remove_block(&rewrite(b"", &HOSTS).unwrap())
                .unwrap()
                .unwrap(),
            b""
        );
        let damaged = format!("*.tmp\n{BEGIN}\n/.agent-flow/*\n");
        assert!(remove_block(damaged.as_bytes()).is_err());
    }

    #[test]
    fn a_block_without_its_end_marker_is_damage() {
        let damaged = format!("*.tmp\n{BEGIN}\n/.agent-flow/*\nmine\n");
        assert!(rewrite(damaged.as_bytes(), &HOSTS).is_err());
        let crlf = format!("{BEGIN}\r\n/.agent-flow/*\r\n{END}\r\n");
        let rewritten = rewrite(crlf.as_bytes(), &HOSTS).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&rewritten).matches(BEGIN).count(),
            1
        );
    }
}
