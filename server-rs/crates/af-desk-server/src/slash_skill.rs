pub const RESERVED_SLASH_COMMANDS: &[&str] = &[
    "compact",
    "restore",
    "btw",
    "side",
    "side-chat",
    "skill",
    "dry-run",
];

pub fn is_reserved_slash_command(name: &str) -> bool {
    let head = name.split(':').next().unwrap_or(name);
    RESERVED_SLASH_COMMANDS
        .iter()
        .any(|reserved| head.eq_ignore_ascii_case(reserved))
}

pub fn is_safe_skill_slug(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn parse_leading_slash_skill(content: &str) -> Option<&str> {
    let trimmed = content.trim_start();
    let rest = trimmed.strip_prefix("/skill:")?;
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let name = &rest[..end];
    (!name.is_empty()).then_some(name)
}

pub fn parse_leading_slash_command(content: &str) -> Option<&str> {
    let trimmed = content.trim_start();
    let rest = trimmed.strip_prefix('/')?;
    if rest.starts_with("skill:") {
        return None;
    }
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let name = &rest[..end];
    if !is_safe_slash_command_name(name) {
        return None;
    }
    Some(name)
}

pub fn is_safe_slash_command_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 || is_reserved_slash_command(name) {
        return false;
    }
    name.split(':').all(is_safe_skill_slug)
}
