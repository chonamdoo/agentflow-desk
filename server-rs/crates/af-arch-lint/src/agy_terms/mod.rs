use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use syn::punctuated::Punctuated;

use crate::adapter::{CheckAdapterViolation, CheckPayload};
use crate::glob::normalize_posix_path;
use crate::schema::CHECK_PROTOCOL_VERSION;

mod checks;
mod patterns;
mod text_loop;

use patterns::{KEYCHAIN_CRATES, PATTERNS_SELF_PATH, PROVIDERS_AGY_PATH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyCheckMode {
    Fs,
    Keychain,
    LaunchSite,
    Subcommand,
    ForbiddenFlags,
    TextLoopCallsite,
    TextLoopDescriptor,
}

impl AgyCheckMode {
    pub fn parse(raw: &str, group: Option<&str>) -> Result<Self, String> {
        use AgyCheckMode::*;
        let r = raw.trim();
        let m = match r {
            "fs" => Fs,
            "keychain" => Keychain,
            "launch-site" => LaunchSite,
            "subcommand" => Subcommand,
            "forbidden-flags" => ForbiddenFlags,
            "callsite" | "text-loop-callsite" => TextLoopCallsite,
            "descriptor" | "text-loop-descriptor" => TextLoopDescriptor,
            _ => return Err(format!("unknown --mode '{r}'")),
        };
        match (m, group.map(str::trim)) {
            (_, None)
            | (Fs | Keychain, Some("credential"))
            | (LaunchSite | Subcommand | ForbiddenFlags, Some("argv"))
            | (TextLoopCallsite | TextLoopDescriptor, Some("text-loop")) => Ok(m),
            (_, Some(g @ ("argv" | "credential" | "text-loop"))) => {
                Err(format!("mode '{r}' is invalid for group '{g}'"))
            }
            (_, Some(g)) => Err(format!(
                "unknown --group '{g}' (expected argv, credential, or text-loop)"
            )),
        }
    }

    pub fn from_rule_id(rule_id: &str) -> Result<Self, String> {
        match rule_id.trim() {
            "agy-no-credential-io" => Ok(Self::Fs),
            "agy-no-keychain" => Ok(Self::Keychain),
            "agy-argv-allowlist" => Ok(Self::LaunchSite),
            "agy-subcommand-allowlist" => Ok(Self::Subcommand),
            "agy-forbidden-flags" => Ok(Self::ForbiddenFlags),
            "agy-no-text-driven-loop" => Ok(Self::TextLoopCallsite),
            "agy-descriptor-no-text-proxy" => Ok(Self::TextLoopDescriptor),
            other => Err(format!("unknown agy_terms rule id '{other}'")),
        }
    }

    pub fn default_rule_id(self) -> &'static str {
        match self {
            Self::Fs => "agy-no-credential-io",
            Self::Keychain => "agy-no-keychain",
            Self::LaunchSite => "agy-argv-allowlist",
            Self::Subcommand => "agy-subcommand-allowlist",
            Self::ForbiddenFlags => "agy-forbidden-flags",
            Self::TextLoopCallsite => "agy-no-text-driven-loop",
            Self::TextLoopDescriptor => "agy-descriptor-no-text-proxy",
        }
    }
}

pub(crate) fn in_words(list: &str, needle: &str) -> bool {
    list.split(' ').any(|w| w == needle)
}
pub(crate) fn is_kc(raw: &str) -> bool {
    in_words(
        KEYCHAIN_CRATES,
        &raw.trim()
            .trim_matches(['"', '\''])
            .to_ascii_lowercase()
            .replace('_', "-"),
    )
}

pub fn run_agy_terms_check(
    target_dir: &Path,
    rule_id: &str,
    mode: AgyCheckMode,
) -> Result<CheckPayload, String> {
    let mut em = Emitter {
        rule_id: rule_id.into(),
        seen: BTreeSet::new(),
        out: Vec::new(),
    };
    let (mut files, mut stack) = (Vec::new(), vec![target_dir.join("server-rs/crates")]);
    while let Some(dir) = stack.pop() {
        if !dir.is_dir() {
            continue;
        }
        for e in fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
            let e = e.map_err(|e| format!("dir entry: {e}"))?;
            let (p, ft) = (
                e.path(),
                e.file_type().map_err(|e| format!("file type: {e}"))?,
            );
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".rs") || n == "Cargo.toml")
            {
                let rel = p
                    .strip_prefix(target_dir)
                    .map_err(|e| format!("strip: {e}"))?;
                files.push((normalize_posix_path(&rel.to_string_lossy()), p));
            }
        }
    }
    let ws = target_dir.join("server-rs/Cargo.toml");
    if mode == AgyCheckMode::Keychain && ws.is_file() {
        files.push(("server-rs/Cargo.toml".into(), ws));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut saw_agy_descriptor = false;
    for (rel, full) in files {
        let toml = rel.ends_with("/Cargo.toml") || rel == "server-rs/Cargo.toml";
        let mut p = rel.split('/');
        let excl = matches!(
            (p.next(), p.next(), p.next(), p.next()),
            (
                Some("server-rs"),
                Some("crates"),
                Some(_),
                Some("tests" | "benches" | "examples")
            )
        );
        if (toml && mode != AgyCheckMode::Keychain) || (!toml && (!rel.ends_with(".rs") || excl)) {
            continue;
        }
        if mode == AgyCheckMode::TextLoopDescriptor && rel != PROVIDERS_AGY_PATH {
            continue;
        }
        if rel == PROVIDERS_AGY_PATH {
            saw_agy_descriptor = true;
        }
        let raw = fs::read_to_string(&full).map_err(|e| format!("read {}: {e}", full.display()))?;
        if toml {
            check_cargo_toml(&rel, &raw, &mut em);
            continue;
        }
        let ast = syn::parse_file(&raw).map_err(|e| format!("parse Rust file '{rel}': {e}"))?;
        let pat_only = rel == PATTERNS_SELF_PATH && !matches!(mode, AgyCheckMode::Fs | AgyCheckMode::LaunchSite)
            && ast.items.iter().all(|i| matches!(i, syn::Item::Const(c) if matches!(&*c.expr, syn::Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_)))));
        if !pat_only {
            match mode {
                AgyCheckMode::TextLoopCallsite => {
                    text_loop::check_callsite_file(&rel, &ast, &mut em);
                }
                AgyCheckMode::TextLoopDescriptor => {
                    text_loop::check_descriptor_file(&rel, &ast, &mut em);
                }
                _ => checks::check_rust_file(mode, &rel, &ast, &mut em),
            }
        }
    }
    if mode == AgyCheckMode::TextLoopDescriptor && !saw_agy_descriptor {
        em.emit(PROVIDERS_AGY_PATH, 1, patterns::MSG_T3_MISSING_DESCRIPTOR);
    }
    Ok(CheckPayload {
        schema_version: CHECK_PROTOCOL_VERSION.into(),
        violations: em.out,
    })
}

pub(crate) struct Emitter {
    rule_id: String,
    seen: BTreeSet<(String, usize, String)>,
    out: Vec<CheckAdapterViolation>,
}
impl Emitter {
    pub(crate) fn emit(&mut self, path: &str, line: usize, msg: &str) {
        let line = line.max(1);
        if self.seen.insert((path.into(), line, msg.into())) {
            let fp = format!("{path}:{line}");
            let v = CheckAdapterViolation {
                rule_id: self.rule_id.clone(),
                path: path.into(),
                line,
                fingerprint: fp,
                message: msg.into(),
            };
            self.out.push(v);
        }
    }
}

fn split_unq(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut q, mut esc) = (Vec::new(), String::new(), None, false);
    for ch in s.chars() {
        if esc {
            esc = false;
        } else if q == Some('"') && ch == '\\' {
            esc = true;
        } else if q == Some(ch) {
            q = None;
        } else if q.is_none() && (ch == '"' || ch == '\'') {
            q = Some(ch);
        } else if q.is_none() && ch == sep {
            out.push(cur.trim().into());
            cur.clear();
            continue;
        }
        cur.push(ch);
    }
    out.push(cur.trim().into());
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TomlSection {
    Other,
    DepContainer,
    DepEntry,
}

fn is_dep_keyword(s: &str) -> bool {
    matches!(
        s,
        "dependencies" | "dev-dependencies" | "build-dependencies"
    )
}

fn unquote_toml(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn parse_toml_str(s: &str) -> Option<String> {
    let t = s.trim();
    let q = t.chars().next().filter(|&c| c == '"' || c == '\'')?;
    let mut out = String::new();
    let mut esc = false;
    for ch in t[1..].chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if q == '"' && ch == '\\' {
            esc = true;
        } else if ch == q {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn split_once_unq(s: &str, sep: char) -> Option<(&str, &str)> {
    let (mut q, mut esc) = (None, false);
    for (idx, ch) in s.char_indices() {
        if esc {
            esc = false;
        } else if q == Some('"') && ch == '\\' {
            esc = true;
        } else if q == Some(ch) {
            q = None;
        } else if q.is_none() && (ch == '"' || ch == '\'') {
            q = Some(ch);
        } else if q.is_none() && ch == sep {
            return Some((s[..idx].trim(), s[idx + ch.len_utf8()..].trim()));
        }
    }
    None
}

fn brace_delta_unq(s: &str) -> isize {
    let (mut delta, mut q, mut esc) = (0isize, None, false);
    for ch in s.chars() {
        if esc {
            esc = false;
        } else if q == Some('"') && ch == '\\' {
            esc = true;
        } else if q == Some(ch) {
            q = None;
        } else if q.is_none() && (ch == '"' || ch == '\'') {
            q = Some(ch);
        } else if q.is_none() {
            match ch {
                '{' => delta += 1,
                '}' => delta -= 1,
                _ => {}
            }
        }
    }
    delta
}

fn split_inline_entries(rhs: &str) -> Option<Vec<String>> {
    let t = rhs.trim();
    if !t.starts_with('{') {
        return None;
    }
    let (mut entries, mut cur) = (Vec::new(), String::new());
    let (mut depth, mut q, mut esc) = (0usize, None, false);
    for ch in t.chars() {
        if esc {
            esc = false;
            cur.push(ch);
            continue;
        }
        if q == Some('"') && ch == '\\' {
            esc = true;
            cur.push(ch);
            continue;
        }
        if q == Some(ch) {
            q = None;
            cur.push(ch);
            continue;
        }
        if q.is_none() && (ch == '"' || ch == '\'') {
            q = Some(ch);
            cur.push(ch);
            continue;
        }
        if q.is_none() {
            match ch {
                '{' | '[' => {
                    depth += 1;
                    if depth == 1 && ch == '{' {
                        continue;
                    }
                }
                '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && ch == '}' {
                        if !cur.trim().is_empty() {
                            entries.push(cur.trim().to_string());
                        }
                        return Some(entries);
                    }
                }
                ',' if depth == 1 => {
                    if !cur.trim().is_empty() {
                        entries.push(cur.trim().to_string());
                        cur.clear();
                    }
                    continue;
                }
                _ => {}
            }
        }
        if depth >= 1 {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        entries.push(cur.trim().to_string());
    }
    Some(entries)
}

fn inline_pkg_is_kc(rhs: &str) -> bool {
    let Some(entries) = split_inline_entries(rhs) else {
        return false;
    };
    entries.iter().any(|entry| {
        split_once_unq(entry, '=').is_some_and(|(k, v)| {
            unquote_toml(k) == "package" && parse_toml_str(v).is_some_and(|p| is_kc(&p))
        })
    })
}

fn inline_container_msg(rhs: &str) -> Option<&'static str> {
    let entries = split_inline_entries(rhs)?;
    for entry in entries {
        if let Some((k, v)) = split_once_unq(&entry, '=') {
            if is_kc(&unquote_toml(k)) {
                return Some("keychain crate dependency is forbidden (T1)");
            }
            if inline_pkg_is_kc(v) {
                return Some("renamed keychain crate dependency is forbidden (T1)");
            }
        }
    }
    None
}

fn check_dep_kv(segs: &[String], rhs: &str, inline_dep_depth: &mut isize) -> Option<&'static str> {
    if segs.is_empty() {
        return inline_container_msg(rhs);
    }
    if is_kc(&segs[0]) {
        Some("keychain crate dependency is forbidden (T1)")
    } else if (segs.len() == 2
        && segs[1] == "package"
        && parse_toml_str(rhs).is_some_and(|v| is_kc(&v)))
        || (segs.len() == 1 && inline_pkg_is_kc(rhs))
    {
        Some("renamed keychain crate dependency is forbidden (T1)")
    } else {
        if segs.len() == 1 && rhs.starts_with('{') && brace_delta_unq(rhs) > 0 {
            *inline_dep_depth = brace_delta_unq(rhs);
        }
        None
    }
}

fn check_cargo_toml(path: &str, content: &str, em: &mut Emitter) {
    let mut section = TomlSection::Other;
    let mut inline_dep_depth = 0isize;
    for (idx, raw) in content.lines().enumerate() {
        let ln = idx + 1;
        let t = split_unq(raw, '#').into_iter().next().unwrap_or_default();
        let t = t.trim();
        if t.contains("\"Win32_Security_Credentials\"")
            || t.contains("'Win32_Security_Credentials'")
        {
            em.emit(
                path,
                ln,
                "Windows Credentials feature dependency is forbidden (T1)",
            );
        }
        if t.is_empty() {
            continue;
        }
        if inline_dep_depth > 0 {
            if let Some((lhs, rhs)) = split_once_unq(t, '=')
                && unquote_toml(lhs) == "package"
                && parse_toml_str(rhs).is_some_and(|v| is_kc(&v))
            {
                em.emit(
                    path,
                    ln,
                    "renamed keychain crate dependency is forbidden (T1)",
                );
            }
            inline_dep_depth = (inline_dep_depth + brace_delta_unq(t)).max(0);
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            if t.starts_with("[[") {
                section = TomlSection::Other;
                continue;
            }
            let segs: Vec<String> = split_unq(t[1..t.len() - 1].trim(), '.')
                .into_iter()
                .map(|s| unquote_toml(&s))
                .collect();
            if segs.last().is_some_and(|s| is_dep_keyword(s))
                || segs
                    .first()
                    .is_some_and(|s| matches!(s.as_str(), "patch" | "replace"))
            {
                section = TomlSection::DepContainer;
            } else if segs.len() >= 2 && is_dep_keyword(&segs[segs.len() - 2]) {
                section = TomlSection::DepEntry;
                if is_kc(&segs[segs.len() - 1]) {
                    em.emit(
                        path,
                        ln,
                        "keychain crate dependency table is forbidden (T1)",
                    );
                }
            } else {
                section = TomlSection::Other;
                if segs.len() >= 2 && segs[1..].iter().any(|x| is_kc(x)) {
                    em.emit(
                        path,
                        ln,
                        "keychain crate dependency table is forbidden (T1)",
                    );
                }
            }
            continue;
        }
        let Some((lhs, rhs)) = split_once_unq(t, '=') else {
            continue;
        };
        let lhs_segs: Vec<String> = split_unq(lhs, '.')
            .into_iter()
            .map(|s| unquote_toml(&s))
            .collect();
        let msg = match section {
            TomlSection::DepContainer => check_dep_kv(&lhs_segs, rhs, &mut inline_dep_depth),
            TomlSection::DepEntry => (lhs_segs.len() == 1
                && lhs_segs[0] == "package"
                && parse_toml_str(rhs).is_some_and(|v| is_kc(&v)))
            .then_some("renamed keychain crate dependency is forbidden (T1)"),
            TomlSection::Other => {
                lhs_segs
                    .iter()
                    .position(|s| is_dep_keyword(s))
                    .and_then(|dep_idx| {
                        check_dep_kv(&lhs_segs[dep_idx + 1..], rhs, &mut inline_dep_depth)
                    })
            }
        };
        if let Some(m) = msg {
            em.emit(path, ln, m);
        }
    }
}

pub(crate) fn has_cfg_test(attrs: &[syn::Attribute]) -> bool {
    fn is_test(meta: &syn::Meta) -> syn::Result<bool> {
        match meta {
            syn::Meta::Path(p) => Ok(p.is_ident("test")),
            syn::Meta::List(l) => {
                let ps = Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated;
                let res: Vec<bool> = l
                    .parse_args_with(ps)?
                    .iter()
                    .map(is_test)
                    .collect::<syn::Result<_>>()?;
                Ok((l.path.is_ident("all") && res.iter().any(|&r| r))
                    || (l.path.is_ident("any") && !res.is_empty() && res.iter().all(|&r| r)))
            }
            syn::Meta::NameValue(_) => Ok(false),
        }
    }
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.parse_args::<syn::Meta>()
                .ok()
                .and_then(|m| is_test(&m).ok())
                .unwrap_or(false)
    })
}
