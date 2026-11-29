use serde::{Deserialize, Serialize};

/// Represents a parsed OpenSSH `Host` block with normalized identity paths and endpoint fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostEntry {
    pub aliases: Vec<String>,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: u16,
    pub identity_files: Vec<String>,
}

/// Canonical SSH endpoint key (`host_name`, `port`, `user`) for duplicate host detection.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SshEndpointKey {
    pub host_name: String,
    pub port: u16,
    pub user: String,
}

/// Result of matching a candidate SSH entry against existing SSH config entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshHostMatch {
    AliasMatch { alias: String },
    EndpointDuplicate { existing_alias: String },
    Distinct,
}

/// Parses an OpenSSH directive path token supporting single quotes, double quotes, and backslash-escaped spaces.
pub fn parse_ssh_path_token(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(inner) = trimmed.strip_prefix('\'')
        && let Some(end) = inner.find('\'')
    {
        return inner[..end].to_string();
    }
    if let Some(inner) = trimmed.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some(next) if matches!(next, '"' | '\\' | ' ') => out.push(next),
                    Some(next) => {
                        out.push('\\');
                        out.push(next);
                    }
                    None => out.push('\\'),
                }
            } else if ch == '"' {
                break;
            } else {
                out.push(ch);
            }
        }
        return out;
    }

    let mut out = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some(' ') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some('#') => out.push('#'),
                Some('\'') => out.push('\''),
                Some('"') => out.push('"'),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            }
        } else if ch == '#' && out.ends_with(char::is_whitespace) {
            break;
        } else {
            out.push(ch);
        }
    }
    out.trim_end().to_string()
}

/// Formats a filesystem path safely for an OpenSSH config `IdentityFile` or path directive.
pub fn format_ssh_path_token(path: &str) -> String {
    if path.is_empty() {
        return "\"\"".to_string();
    }
    let needs_quoting = path
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '#' | '"' | '\'' | '\\'));
    if !needs_quoting {
        return path.to_string();
    }
    if !path.contains('\'') {
        return format!("'{path}'");
    }
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// Parses OpenSSH config text into structured `Host` entries.
pub fn parse_ssh_config_hosts(content: &str) -> Vec<SshHostEntry> {
    let mut entries = Vec::new();
    let mut current: Option<SshHostEntry> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((keyword, value)) = split_ssh_directive(line) else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("Host") {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            let aliases = value
                .split_whitespace()
                .map(ToString::to_string)
                .collect();
            current = Some(SshHostEntry {
                aliases,
                host_name: None,
                user: None,
                port: 22,
                identity_files: Vec::new(),
            });
            continue;
        }

        let Some(entry) = current.as_mut() else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("HostName") {
            let clean = parse_ssh_path_token(value);
            if !clean.is_empty() {
                entry.host_name = Some(clean);
            }
        } else if keyword.eq_ignore_ascii_case("User") {
            let clean = parse_ssh_path_token(value);
            if !clean.is_empty() {
                entry.user = Some(clean);
            }
        } else if keyword.eq_ignore_ascii_case("Port") {
            if let Ok(p) = value.trim().parse::<u16>()
                && p > 0
            {
                entry.port = p;
            }
        } else if keyword.eq_ignore_ascii_case("IdentityFile") {
            let clean = parse_ssh_path_token(value);
            if !clean.is_empty() {
                entry.identity_files.push(clean);
            }
        }
    }

    if let Some(last) = current {
        entries.push(last);
    }
    entries
}

fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let mut split_at = None;
    for (idx, ch) in line.char_indices() {
        if ch.is_whitespace() || ch == '=' {
            split_at = Some((idx, ch.len_utf8()));
            break;
        }
    }
    let (idx, sep_len) = split_at?;
    let key = line[..idx].trim();
    let rest = line[idx + sep_len..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    if key.is_empty() {
        None
    } else {
        Some((key, rest))
    }
}

/// Builds a normalized endpoint key (`host_name`, `port`, `user`) for an SSH host entry.
pub fn ssh_endpoint_key(entry: &SshHostEntry) -> Option<SshEndpointKey> {
    let host = entry
        .host_name
        .as_deref()
        .or_else(|| entry.aliases.first().map(String::as_str))?
        .trim()
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let user = entry
        .user
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    Some(SshEndpointKey {
        host_name: host,
        port: if entry.port == 0 { 22 } else { entry.port },
        user,
    })
}

/// Checks whether a candidate SSH entry matches an existing alias or duplicates an existing endpoint.
pub fn match_ssh_host_entry(existing: &[SshHostEntry], candidate: &SshHostEntry) -> SshHostMatch {
    for item in existing {
        for cand_alias in &candidate.aliases {
            if item
                .aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(cand_alias))
            {
                return SshHostMatch::AliasMatch {
                    alias: cand_alias.clone(),
                };
            }
        }
    }
    if let Some(cand_key) = ssh_endpoint_key(candidate) {
        for item in existing {
            if ssh_endpoint_key(item).as_ref() == Some(&cand_key) {
                let existing_alias = item
                    .aliases
                    .first()
                    .cloned()
                    .unwrap_or_else(|| cand_key.host_name.clone());
                return SshHostMatch::EndpointDuplicate { existing_alias };
            }
        }
    }
    SshHostMatch::Distinct
}

/// Formats an SSH host block deterministically using safe path quoting.
pub fn format_ssh_host_block(entry: &SshHostEntry) -> String {
    let mut lines = Vec::new();
    let aliases = if entry.aliases.is_empty() {
        "default".to_string()
    } else {
        entry.aliases.join(" ")
    };
    lines.push(format!("Host {aliases}"));
    if let Some(host_name) = entry.host_name.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  HostName {host_name}"));
    }
    if let Some(user) = entry.user.as_deref().filter(|s| !s.is_empty()) {
        lines.push(format!("  User {user}"));
    }
    if entry.port != 22 && entry.port > 0 {
        lines.push(format!("  Port {}", entry.port));
    }
    for id_file in &entry.identity_files {
        if !id_file.trim().is_empty() {
            lines.push(format!("  IdentityFile {}", format_ssh_path_token(id_file)));
        }
    }
    lines.join("\n")
}

/// Assembles a UTF-8 safe sanitized filename capped at `max_bytes` without splitting multibyte characters.
pub fn assemble_utf8_safe_filename(
    prefix: &str,
    label: &str,
    suffix: &str,
    max_bytes: usize,
) -> String {
    let sanitized: String = label
        .chars()
        .map(|ch| {
            if ch.is_control()
                || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let core = if trimmed.is_empty() { "item" } else { trimmed };

    let fixed_bytes = prefix.len().saturating_add(suffix.len());
    let allowed_core_bytes = max_bytes.saturating_sub(fixed_bytes);
    let mut cut = 0usize;
    for (idx, ch) in core.char_indices() {
        let end = idx + ch.len_utf8();
        if end <= allowed_core_bytes {
            cut = end;
        } else {
            break;
        }
    }
    let truncated_core = &core[..cut];
    let assembled = format!("{prefix}{truncated_core}{suffix}");
    if assembled.len() <= max_bytes {
        return assembled;
    }
    let mut fallback_cut = 0usize;
    for (idx, ch) in assembled.char_indices() {
        let end = idx + ch.len_utf8();
        if end <= max_bytes {
            fallback_cut = end;
        } else {
            break;
        }
    }
    assembled[..fallback_cut].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_quoted_double_quoted_and_backslash_escaped_paths() {
        assert_eq!(
            parse_ssh_path_token("'/Users/alice/my keys/id_ed25519'"),
            "/Users/alice/my keys/id_ed25519"
        );
        assert_eq!(
            parse_ssh_path_token("/Users/alice/my\\ keys/id_ed25519"),
            "/Users/alice/my keys/id_ed25519"
        );
        assert_eq!(
            parse_ssh_path_token("\"/Users/alice/my keys/id_rsa\""),
            "/Users/alice/my keys/id_rsa"
        );
        assert_eq!(
            parse_ssh_path_token("/Users/alice/plain/id_ed25519 # work key"),
            "/Users/alice/plain/id_ed25519"
        );
    }

    #[test]
    fn formats_paths_with_spaces_or_quotes_roundtrip() {
        let spaced = "/Users/bob/SSH Keys/prod key";
        let tok = format_ssh_path_token(spaced);
        assert_eq!(tok, "'/Users/bob/SSH Keys/prod key'");
        assert_eq!(parse_ssh_path_token(&tok), spaced);

        let with_single_quote = "/Users/bob/o'reilly/id_ed25519";
        let tok2 = format_ssh_path_token(with_single_quote);
        assert_eq!(parse_ssh_path_token(&tok2), with_single_quote);
    }

    #[test]
    fn matches_alias_vs_endpoint_duplicate_distinctly() {
        let config = "\
Host build-mac
  HostName 10.0.0.42
  User namdoo
  Port 2222
  IdentityFile '/Users/namdoo/my keys/mac_ed25519'

Host staging-box
  HostName staging.example.com
  User deploy
  IdentityFile /Users/namdoo/other\\ keys/staging_key
";
        let hosts = parse_ssh_config_hosts(config);
        assert_eq!(hosts.len(), 2);
        assert_eq!(
            hosts[0].identity_files,
            vec!["/Users/namdoo/my keys/mac_ed25519"]
        );
        assert_eq!(
            hosts[1].identity_files,
            vec!["/Users/namdoo/other keys/staging_key"]
        );

        let same_alias = SshHostEntry {
            aliases: vec!["BUILD-MAC".to_string()],
            host_name: Some("10.0.0.99".to_string()),
            user: Some("other".to_string()),
            port: 22,
            identity_files: Vec::new(),
        };
        assert_eq!(
            match_ssh_host_entry(&hosts, &same_alias),
            SshHostMatch::AliasMatch {
                alias: "BUILD-MAC".to_string()
            }
        );

        let same_endpoint_new_alias = SshHostEntry {
            aliases: vec!["mac-qa-alias".to_string()],
            host_name: Some("10.0.0.42".to_string()),
            user: Some("namdoo".to_string()),
            port: 2222,
            identity_files: Vec::new(),
        };
        assert_eq!(
            match_ssh_host_entry(&hosts, &same_endpoint_new_alias),
            SshHostMatch::EndpointDuplicate {
                existing_alias: "build-mac".to_string()
            }
        );

        let different_port = SshHostEntry {
            aliases: vec!["mac-qa-other-port".to_string()],
            host_name: Some("10.0.0.42".to_string()),
            user: Some("namdoo".to_string()),
            port: 22,
            identity_files: Vec::new(),
        };
        assert_eq!(
            match_ssh_host_entry(&hosts, &different_port),
            SshHostMatch::Distinct
        );
    }

    #[test]
    fn assembles_multibyte_utf8_filenames_without_boundary_panic() {
        let name = assemble_utf8_safe_filename("ssh-", "개발자/맥북:🚀테스트", ".conf", 20);
        assert!(name.len() <= 20);
        assert!(name.starts_with("ssh-"));
        assert!(name.ends_with(".conf"));
        assert!(std::str::from_utf8(name.as_bytes()).is_ok());
        assert!(!name.contains('/'));
        assert!(!name.contains(':'));

        let tiny = assemble_utf8_safe_filename("k-", "한글제목", ".key", 7);
        assert!(tiny.len() <= 7);
        assert!(std::str::from_utf8(tiny.as_bytes()).is_ok());
    }
}
