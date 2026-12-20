use std::cmp::Ordering;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrereleaseIdent {
    Numeric(u64),
    AlphaNumeric(String),
}

impl Ord for PrereleaseIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Numeric(a), Self::Numeric(b)) => a.cmp(b),
            (Self::Numeric(_), Self::AlphaNumeric(_)) => Ordering::Less,
            (Self::AlphaNumeric(_), Self::Numeric(_)) => Ordering::Greater,
            (Self::AlphaNumeric(a), Self::AlphaNumeric(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PrereleaseIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone)]
pub struct ParsedCliVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<PrereleaseIdent>,
    pub build: Option<String>,
}

impl ParsedCliVersion {
    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    pub fn canonical(&self) -> String {
        let mut out = format!("{}.{}.{}", self.major, self.minor, self.patch);
        if !self.prerelease.is_empty() {
            out.push('-');
            for (idx, part) in self.prerelease.iter().enumerate() {
                if idx > 0 {
                    out.push('.');
                }
                match part {
                    PrereleaseIdent::Numeric(n) => out.push_str(&n.to_string()),
                    PrereleaseIdent::AlphaNumeric(s) => out.push_str(s),
                }
            }
        }
        out
    }
}

impl PartialEq for ParsedCliVersion {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for ParsedCliVersion {}

impl Ord for ParsedCliVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        match self
            .major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
        {
            Ordering::Equal => {}
            ord => return ord,
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                for idx in 0..self.prerelease.len().max(other.prerelease.len()) {
                    match (self.prerelease.get(idx), other.prerelease.get(idx)) {
                        (None, Some(_)) => return Ordering::Less,
                        (Some(_), None) => return Ordering::Greater,
                        (Some(a), Some(b)) => {
                            let ord = a.cmp(b);
                            if ord != Ordering::Equal {
                                return ord;
                            }
                        }
                        (None, None) => break,
                    }
                }
                Ordering::Equal
            }
        }
    }
}

impl PartialOrd for ParsedCliVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver_numeric_part(raw: &str) -> Option<u64> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if raw.len() > 1 && raw.starts_with('0') {
        return None;
    }
    raw.parse::<u64>().ok()
}

fn is_valid_ident(raw: &str) -> bool {
    !raw.is_empty() && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn parse_strict_cli_version(raw: &str) -> Option<ParsedCliVersion> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = match trimmed.as_bytes() {
        [b'v' | b'V', next, ..] if next.is_ascii_digit() => &trimmed[1..],
        _ => trimmed,
    };
    let (core_and_pre, build) = match stripped.split_once('+') {
        Some((left, raw_build)) => {
            if raw_build.is_empty() || !raw_build.split('.').all(is_valid_ident) {
                return None;
            }
            (left, Some(raw_build.to_string()))
        }
        None => (stripped, None),
    };
    let (core, raw_pre) = match core_and_pre.split_once('-') {
        Some((left, pre)) => (left, Some(pre)),
        None => (core_and_pre, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let major = parse_semver_numeric_part(parts[0])?;
    let minor = parse_semver_numeric_part(parts[1])?;
    let patch = if parts.len() == 3 {
        parse_semver_numeric_part(parts[2])?
    } else {
        0
    };
    let prerelease = match raw_pre {
        Some(pre) => {
            if pre.is_empty() {
                return None;
            }
            let mut idents = Vec::new();
            for seg in pre.split('.') {
                if !is_valid_ident(seg) {
                    return None;
                }
                if seg.bytes().all(|b| b.is_ascii_digit()) {
                    let num = parse_semver_numeric_part(seg)?;
                    idents.push(PrereleaseIdent::Numeric(num));
                } else {
                    idents.push(PrereleaseIdent::AlphaNumeric(seg.to_string()));
                }
            }
            idents
        }
        None => Vec::new(),
    };
    Some(ParsedCliVersion {
        major,
        minor,
        patch,
        prerelease,
        build,
    })
}

pub fn parse_release_tag_version(tag: &str, allowed_prefixes: &[&str]) -> Option<ParsedCliVersion> {
    let trimmed = tag.trim();
    if trimmed.is_empty() {
        return None;
    }
    for prefix in allowed_prefixes {
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            return parse_strict_cli_version(rest);
        }
    }
    if trimmed.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return parse_strict_cli_version(trimmed);
    }
    None
}

pub fn parse_cli_version_from_output(output: &str) -> Option<ParsedCliVersion> {
    let first_line = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    if let Some(parsed) = parse_strict_cli_version(first_line) {
        return Some(parsed);
    }
    for raw_token in first_line.split_whitespace() {
        let token =
            raw_token.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '[' | ']'));
        if token.is_empty() {
            continue;
        }
        if let Some(parsed) = parse_strict_cli_version(token) {
            return Some(parsed);
        }
        for prefix in ["rust-v", "cli-v", "release-v"] {
            if let Some(rest) = token.strip_prefix(prefix)
                && rest.as_bytes().first().is_some_and(u8::is_ascii_digit)
                && let Some(parsed) = parse_strict_cli_version(rest)
            {
                return Some(parsed);
            }
        }
    }
    None
}

pub fn normalize_cli_version(raw: &str) -> Option<String> {
    parse_cli_version_from_output(raw).map(|v| v.canonical())
}

pub fn compare_cli_versions(a: &str, b: &str) -> Option<Ordering> {
    let left = parse_cli_version_from_output(a)?;
    let right = parse_cli_version_from_output(b)?;
    Some(left.cmp(&right))
}

pub fn is_version_compatible(
    parsed: &ParsedCliVersion,
    min_version: Option<&str>,
    max_major: Option<u64>,
) -> bool {
    if let Some(min_raw) = min_version {
        let Some(min_parsed) = parse_strict_cli_version(min_raw) else {
            return false;
        };
        if parsed < &min_parsed {
            return false;
        }
    }
    if let Some(max_maj) = max_major
        && parsed.major > max_maj
    {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_multi_digit_minor_downgrade_and_prerelease() {
        assert_eq!(compare_cli_versions("1.9", "1.10"), Some(Ordering::Less));
        assert_eq!(
            compare_cli_versions("1.9.0", "1.10.0"),
            Some(Ordering::Less)
        );
        assert_eq!(compare_cli_versions("2.0", "1.9"), Some(Ordering::Greater));
        assert_eq!(
            compare_cli_versions("2.0.0", "1.9.9"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_cli_versions("1.2.3-alpha.1", "1.2.3-beta.1"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_cli_versions("1.2.3-beta.2", "1.2.3-beta.11"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_cli_versions("1.2.3-rc.1", "1.2.3"),
            Some(Ordering::Less)
        );
    }

    #[test]
    fn equivalent_representations_normalize_identically() {
        assert_eq!(
            compare_cli_versions("v1.2.3", "1.2.3"),
            Some(Ordering::Equal)
        );
        assert_eq!(compare_cli_versions("1.2", "1.2.0"), Some(Ordering::Equal));
        assert_eq!(
            compare_cli_versions("1.2.3+build.1", "1.2.3+build.2"),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare_cli_versions("codex-cli 0.179.0", "rust-v0.179.0"),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare_cli_versions("2.1.353 (Claude Code)", "v2.1.353"),
            Some(Ordering::Equal)
        );
        assert_eq!(normalize_cli_version("v1.9"), Some("1.9.0".to_string()));
    }

    #[test]
    fn unparseable_versions_fail_closed() {
        for bad in [
            "", "unknown", "dev", "1", "01.2.3", "1.2.3.4", "1.2.3-", "1.2.3+", "v",
        ] {
            assert!(
                parse_strict_cli_version(bad).is_none(),
                "expected None for {bad:?}"
            );
        }
        assert_eq!(compare_cli_versions("1.0.0", "corrupted"), None);
        assert_eq!(compare_cli_versions("unknown", "1.0.0"), None);
    }

    #[test]
    fn release_tag_prefixes_and_compatibility_range_are_enforced() {
        let codex = parse_release_tag_version("rust-v0.179.0", &["rust-v", "v"]).expect("codex");
        assert_eq!(codex.canonical(), "0.179.0");
        assert!(!codex.is_prerelease());
        assert!(parse_release_tag_version("docs-2026.12", &["rust-v", "v"]).is_none());

        let pre = parse_release_tag_version("v2.0.0-rc.1", &["v"]).expect("prerelease");
        assert!(pre.is_prerelease());

        assert!(is_version_compatible(&codex, Some("0.1.0"), Some(1)));
        assert!(!is_version_compatible(&codex, Some("1.0.0"), None));
        assert!(!is_version_compatible(&pre, Some("0.1.0"), Some(1)));
    }
}
