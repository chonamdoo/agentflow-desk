use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use syn::punctuated::Punctuated;

use crate::adapter::{CheckAdapterViolation, CheckPayload};
use crate::glob::normalize_posix_path;
use crate::schema::CHECK_PROTOCOL_VERSION;

mod checks;
mod patterns;

use patterns::{KEYCHAIN_CRATES, PATTERNS_SELF_PATH};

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
        let raw = fs::read_to_string(&full).map_err(|e| format!("read {}: {e}", full.display()))?;
        if toml {
            check_cargo_toml(&rel, &raw, &mut em);
            continue;
        }
        let ast = syn::parse_file(&raw).map_err(|e| format!("parse Rust file '{rel}': {e}"))?;
        let pat_only = rel == PATTERNS_SELF_PATH && !matches!(mode, AgyCheckMode::Fs | AgyCheckMode::LaunchSite)
            && ast.items.iter().all(|i| matches!(i, syn::Item::Const(c) if matches!(&*c.expr, syn::Expr::Lit(l) if matches!(l.lit, syn::Lit::Str(_)))));
        if !pat_only {
            checks::check_rust_file(mode, &rel, &ast, &mut em);
        }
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

fn check_cargo_toml(path: &str, content: &str, em: &mut Emitter) {
    for (idx, raw) in content.lines().enumerate() {
        let (ln, t) = (
            idx + 1,
            split_unq(raw, '#').into_iter().next().unwrap_or_default(),
        );
        let msg = if t.starts_with('[') && t.ends_with(']') {
            let s = split_unq(t.trim_matches(['[', ']']).trim(), '.');
            (s.len() >= 2 && s[1..].iter().any(|x| is_kc(x)))
                .then_some("keychain crate dependency table is forbidden (T1)")
        } else if let Some((lhs, rhs)) = t.split_once('=') {
            if split_unq(lhs, '.').first().is_some_and(|k| is_kc(k)) {
                Some("keychain crate dependency is forbidden (T1)")
            } else {
                rhs.split_once("package").and_then(|(_, r)| {
                    let v = r.trim_start().strip_prefix('=').map_or("", str::trim_start);
                    let q = v.chars().next().filter(|&c| c == '"' || c == '\'')?;
                    is_kc(&v[1..1 + v[1..].find(q)?])
                        .then_some("renamed keychain crate dependency is forbidden (T1)")
                })
            }
        } else {
            None
        };
        if let Some(m) = msg {
            em.emit(path, ln, m);
        }
        if t.contains("\"Win32_Security_Credentials\"")
            || t.contains("'Win32_Security_Credentials'")
        {
            let m = "Windows Credentials feature dependency is forbidden (T1)";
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
