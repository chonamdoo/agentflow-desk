use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use syn::punctuated::Punctuated;

use crate::adapter::{CheckAdapterViolation, CheckPayload};
use crate::glob::normalize_posix_path;
use crate::schema::CHECK_PROTOCOL_VERSION;

mod checks;
mod patterns;

use patterns::{
    KEYCHAIN_CRATES, PATTERNS_SELF_PATH, VAULT_CARGO_TOML_PATH, VAULT_OS_KEYSTORE_PATH,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyCheckMode {
    Fs,
    Keychain,
    LaunchSite,
    Subcommand,
    ForbiddenFlags,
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
            _ => return Err(format!("unknown --mode '{r}'")),
        };
        match (m, group.map(str::trim)) {
            (_, None)
            | (Fs | Keychain, Some("credential"))
            | (LaunchSite | Subcommand | ForbiddenFlags, Some("argv")) => Ok(m),
            (_, Some(g @ ("argv" | "credential"))) => {
                Err(format!("mode '{r}' is invalid for group '{g}'"))
            }
            (_, Some(g)) => Err(format!(
                "unknown --group '{g}' (expected argv or credential)"
            )),
        }
    }

    pub fn default_rule_id(self) -> &'static str {
        match self {
            Self::Fs => "agy-no-credential-io",
            Self::Keychain => "agy-no-keychain",
            Self::LaunchSite => "agy-argv-allowlist",
            Self::Subcommand => "agy-subcommand-allowlist",
            Self::ForbiddenFlags => "agy-forbidden-flags",
        }
    }
}

pub(crate) fn in_words(list: &str, needle: &str) -> bool {
    list.split(' ').any(|w| w == needle)
}
fn norm_kc(raw: &str) -> String {
    raw.trim()
        .trim_matches(['"', '\''])
        .to_ascii_lowercase()
        .replace('_', "-")
}
pub(crate) fn is_forbidden_kc_dep(path: &str, raw: &str) -> bool {
    let n = norm_kc(raw);
    in_words(KEYCHAIN_CRATES, &n) && !(path == VAULT_CARGO_TOML_PATH && n == "keyring")
}
pub(crate) fn is_forbidden_kc_ident(path: &str, raw: &str) -> bool {
    let n = norm_kc(raw);
    in_words(KEYCHAIN_CRATES, &n) && !(path == VAULT_OS_KEYSTORE_PATH && n == "keyring")
}

pub fn run_agy_terms_check(
    target_dir: &Path,
    rule_id: &str,
    mode: AgyCheckMode,
) -> Result<CheckPayload, String> {
    let mut results = run_agy_terms_checks_batch(target_dir, &[(rule_id, mode)])?;
    Ok(results.pop().unwrap_or_else(|| CheckPayload {
        schema_version: CHECK_PROTOCOL_VERSION.into(),
        violations: Vec::new(),
    }))
}

pub fn run_agy_terms_checks_batch(
    target_dir: &Path,
    rules: &[(&str, AgyCheckMode)],
) -> Result<Vec<CheckPayload>, String> {
    run_agy_terms_checks_batch_bounded(
        target_dir,
        rules,
        crate::adapter::MAX_CONCURRENT_ADAPTERS,
        None,
    )
}

pub(crate) fn run_agy_terms_checks_batch_bounded(
    target_dir: &Path,
    rules: &[(&str, AgyCheckMode)],
    max_workers: usize,
    timeout: Option<Duration>,
) -> Result<Vec<CheckPayload>, String> {
    if rules.is_empty() {
        return Ok(Vec::new());
    }
    let deadline = timeout.map(|d| Instant::now() + d);
    let want_keychain = rules.iter().any(|&(_, m)| m == AgyCheckMode::Keychain);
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
    if want_keychain && ws.is_file() {
        files.push(("server-rs/Cargo.toml".into(), ws));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let work: Vec<(String, std::path::PathBuf, bool)> = files
        .into_iter()
        .filter_map(|(rel, full)| {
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
            if (toml && !want_keychain) || (!toml && (!rel.ends_with(".rs") || excl)) {
                None
            } else {
                Some((rel, full, toml))
            }
        })
        .collect();

    let process_chunk =
        |chunk: &[(String, std::path::PathBuf, bool)]| -> Result<Vec<Emitter>, String> {
            let mut ems: Vec<Emitter> = rules.iter().map(|&(id, _)| Emitter::new(id)).collect();
            for (rel, full, toml) in chunk {
                if deadline.is_some_and(|dl| Instant::now() >= dl) {
                    return Err("adapter_timeout: agy batch check exceeded timeout".to_string());
                }
                let raw = fs::read_to_string(full)
                    .map_err(|e| format!("read {}: {e}", full.display()))?;
                if *toml {
                    for (idx, &(_, mode)) in rules.iter().enumerate() {
                        if mode == AgyCheckMode::Keychain {
                            check_cargo_toml(rel, &raw, &mut ems[idx]);
                        }
                    }
                    continue;
                }
                let ast =
                    syn::parse_file(&raw).map_err(|e| format!("parse Rust file '{rel}': {e}"))?;
                let is_patterns_self = rel == PATTERNS_SELF_PATH;
                let all_const_str = is_patterns_self
                && ast.items.iter().all(|i| {
                    matches!(i, syn::Item::Const(c) if matches!(&*c.expr, syn::Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_))))
                });
                for (idx, &(_, mode)) in rules.iter().enumerate() {
                    let pat_only = is_patterns_self
                        && !matches!(mode, AgyCheckMode::Fs | AgyCheckMode::LaunchSite)
                        && all_const_str;
                    if !pat_only {
                        checks::check_rust_file(mode, rel, &ast, &mut ems[idx]);
                    }
                }
            }
            Ok(ems)
        };

    let n_threads = thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(max_workers.max(1))
        .min(work.len().max(1));

    let chunk_results: Vec<Result<Vec<Emitter>, String>> = if work.len() <= 8 || n_threads <= 1 {
        vec![process_chunk(&work)]
    } else {
        let chunk_size = work.len().div_ceil(n_threads).max(1);
        thread::scope(|scope| {
            let handles: Vec<_> = work
                .chunks(chunk_size)
                .map(|chunk| scope.spawn(move || process_chunk(chunk)))
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err("agy check worker panicked".to_string()))
                })
                .collect()
        })
    };

    let mut merged: Vec<Emitter> = rules.iter().map(|&(id, _)| Emitter::new(id)).collect();
    for res in chunk_results {
        let ems = res?;
        for (dst, src) in merged.iter_mut().zip(ems) {
            for v in src.into_violations() {
                if dst.seen.insert((v.path.clone(), v.line, v.message.clone())) {
                    dst.out.push(v);
                }
            }
        }
    }

    Ok(merged
        .into_iter()
        .map(|em| CheckPayload {
            schema_version: CHECK_PROTOCOL_VERSION.into(),
            violations: em.into_violations(),
        })
        .collect())
}

pub(crate) struct Emitter {
    rule_id: String,
    seen: BTreeSet<(String, usize, String)>,
    out: Vec<CheckAdapterViolation>,
}
impl Emitter {
    pub(crate) fn new(rule_id: impl Into<String>) -> Self {
        Self {
            rule_id: rule_id.into(),
            seen: BTreeSet::new(),
            out: Vec::new(),
        }
    }

    pub(crate) fn into_violations(self) -> Vec<CheckAdapterViolation> {
        self.out
    }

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

fn inline_pkg_is_kc(path: &str, rhs: &str) -> bool {
    let Some(entries) = split_inline_entries(rhs) else {
        return false;
    };
    entries.iter().any(|entry| {
        split_once_unq(entry, '=').is_some_and(|(k, v)| {
            unquote_toml(k) == "package"
                && parse_toml_str(v).is_some_and(|p| is_forbidden_kc_dep(path, &p))
        })
    })
}

fn inline_container_msg(path: &str, rhs: &str) -> Option<&'static str> {
    let entries = split_inline_entries(rhs)?;
    for entry in entries {
        if let Some((k, v)) = split_once_unq(&entry, '=') {
            if is_forbidden_kc_dep(path, &unquote_toml(k)) {
                return Some("keychain crate dependency is forbidden (T1)");
            }
            if inline_pkg_is_kc(path, v) {
                return Some("renamed keychain crate dependency is forbidden (T1)");
            }
        }
    }
    None
}

fn check_dep_kv(
    path: &str,
    segs: &[String],
    rhs: &str,
    inline_dep_depth: &mut isize,
) -> Option<&'static str> {
    if segs.is_empty() {
        return inline_container_msg(path, rhs);
    }
    if is_forbidden_kc_dep(path, &segs[0]) {
        Some("keychain crate dependency is forbidden (T1)")
    } else if (segs.len() == 2
        && segs[1] == "package"
        && parse_toml_str(rhs).is_some_and(|v| is_forbidden_kc_dep(path, &v)))
        || (segs.len() == 1 && inline_pkg_is_kc(path, rhs))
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
                && parse_toml_str(rhs).is_some_and(|v| is_forbidden_kc_dep(path, &v))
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
                if is_forbidden_kc_dep(path, &segs[segs.len() - 1]) {
                    em.emit(
                        path,
                        ln,
                        "keychain crate dependency table is forbidden (T1)",
                    );
                }
            } else {
                section = TomlSection::Other;
                if segs.len() >= 2 && segs[1..].iter().any(|x| is_forbidden_kc_dep(path, x)) {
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
            TomlSection::DepContainer => check_dep_kv(path, &lhs_segs, rhs, &mut inline_dep_depth),
            TomlSection::DepEntry => (lhs_segs.len() == 1
                && lhs_segs[0] == "package"
                && parse_toml_str(rhs).is_some_and(|v| is_forbidden_kc_dep(path, &v)))
            .then_some("renamed keychain crate dependency is forbidden (T1)"),
            TomlSection::Other => {
                lhs_segs
                    .iter()
                    .position(|s| is_dep_keyword(s))
                    .and_then(|dep_idx| {
                        check_dep_kv(path, &lhs_segs[dep_idx + 1..], rhs, &mut inline_dep_depth)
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
