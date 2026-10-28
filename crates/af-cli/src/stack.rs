//! `af stack detect [--json] [--max-depth N]` (design §6, R15 r1 §2.3·D-P8,
//! §20.2 PR 7): scan the working tree of the current checkout into an
//! `af_core::detect::Tree` and print the pure detection report.
//!
//! Read-only: it opens directories and manifest files without following
//! symlinks and asks git which paths are ignored (`git check-ignore`, the
//! git pinned at install, under the controller git environment of §7.2 —
//! shared with install: no optional locks, no system config, no fsmonitor,
//! the kit gitconfig as global).
//! It writes nothing, records nothing and uses no network.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use af_core::detect::{
    self, Content, DEFAULT_MAX_DEPTH, Dir, File, MAX_DEPTH_LIMIT, MAX_MANIFEST_BYTES, RULES,
    Report, Tree,
};

pub const USAGE: &str = "usage: af stack detect [--json] [--max-depth N]";

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub json: bool,
    pub max_depth: u32,
}

/// Exact options only: each at most once, no abbreviation, no checkout
/// naming (R15 r1 §4.3).
pub fn parse(args: &[String]) -> Result<Options, String> {
    let mut json = false;
    let mut depth: Option<u32> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--json" if !json => json = true,
            "--max-depth" if depth.is_none() => {
                let value = iter.next().ok_or("--max-depth needs a value")?;
                let n = (!value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| value.parse::<u32>().ok())
                    .flatten()
                    .filter(|n| *n <= MAX_DEPTH_LIMIT)
                    .ok_or_else(|| {
                        format!("--max-depth takes an integer from 0 to {MAX_DEPTH_LIMIT}, got {value:?}")
                    })?;
                depth = Some(n);
            }
            other => return Err(format!("unexpected argument {other:?}")),
        }
    }
    Ok(Options {
        json,
        max_depth: depth.unwrap_or(DEFAULT_MAX_DEPTH),
    })
}

/// One path component for output: valid UTF-8 kept except `%`, which is
/// `%25`; every invalid byte is `%XX` (design §9 v2.10, bijective).
fn encode(component: &[u8]) -> String {
    let mut out = String::new();
    for chunk in component.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c == '%' {
                out.push_str("%25");
            } else {
                out.push(c);
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A directory being scanned: its raw relative path (for the filesystem and
/// git) next to the node handed to the pure function.
struct Scan {
    raw: Vec<u8>,
    node: Dir,
}

fn join_raw(parent: &[u8], name: &[u8]) -> Vec<u8> {
    if parent.is_empty() {
        name.to_vec()
    } else {
        let mut out = parent.to_vec();
        out.push(b'/');
        out.extend_from_slice(name);
        out
    }
}

fn join_shown(parent: &str, name: &str) -> String {
    if parent == "." {
        name.to_owned()
    } else {
        format!("{parent}/{name}")
    }
}

fn abs(top: &Path, raw: &[u8]) -> PathBuf {
    if raw.is_empty() {
        top.to_path_buf()
    } else {
        top.join(Path::new(std::ffi::OsStr::from_bytes(raw)))
    }
}

/// Which of `paths` (raw, relative to `top`) git ignores: `check-ignore`
/// under the shared controller git environment (§7.2).
struct Git {
    binary: PathBuf,
    leader: PathBuf,
}

impl Git {
    fn ignored(&self, top: &Path, paths: &[Vec<u8>]) -> Result<Vec<bool>, String> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let mut child = af_install::install::controller_git_command(&self.binary, &self.leader)
            .args(["check-ignore", "-z", "--stdin"])
            .current_dir(top)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run {}: {e}", self.binary.display()))?;
        // Every path goes in as `./<path>`: a name such as `:x`, `:!y` or
        // `:(glob)z` is then never read as pathspec magic. (`check-ignore`
        // refuses `GIT_LITERAL_PATHSPECS=1` — "magic not supported:
        // 'literal'", git 2.43.) The answer echoes each path as given.
        let quoted: Vec<Vec<u8>> = paths
            .iter()
            .map(|p| [b"./", p.as_slice()].concat())
            .collect();
        let mut input = Vec::new();
        for path in &quoted {
            input.extend_from_slice(path);
            input.push(0);
        }
        let mut stdin = child.stdin.take().expect("piped");
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let output = child
            .wait_with_output()
            .map_err(|e| format!("git check-ignore: {e}"))?;
        let _ = writer.join();
        match output.status.code() {
            Some(0 | 1) => {}
            _ => {
                return Err(format!(
                    "git check-ignore failed: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        let listed: std::collections::BTreeSet<&[u8]> = output
            .stdout
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .collect();
        Ok(quoted
            .iter()
            .map(|p| listed.contains(p.as_slice()))
            .collect())
    }
}

/// The bytes of a manifest that is a regular file, bounded.
fn read_manifest(path: &Path) -> Content {
    let mut file = match af_install::fsutil::open_nofollow(path) {
        Ok(file) => file,
        Err(e) => return Content::Unreadable(format!("cannot be read: {e}")),
    };
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_MANIFEST_BYTES).unwrap_or(u64::MAX) + 1;
    if let Err(e) = (&mut file).take(limit).read_to_end(&mut bytes) {
        return Content::Unreadable(format!("cannot be read: {e}"));
    }
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Content::Unreadable(format!("is larger than {MAX_MANIFEST_BYTES} bytes"));
    }
    Content::Bytes(bytes)
}

/// A child directory found while reading `level[parent]`.
struct Child {
    parent: usize,
    scan: Scan,
}

/// Breadth-first scan of `top` down to `max_depth`; one `check-ignore` per
/// level. Directories that `detect::skip_reason` excludes — including the
/// platform folders an app root owns, decided from the parent's manifests —
/// are named in the tree but never opened.
fn scan(top: &Path, max_depth: u32, git: &Git) -> Result<Tree, String> {
    let mut tree = Tree::default();
    let mut level = vec![Scan {
        raw: Vec::new(),
        node: Dir {
            path: ".".to_owned(),
            ..Dir::default()
        },
    }];
    while !level.is_empty() {
        let mut children: Vec<Child> = Vec::new();
        let mut file_slots: Vec<(usize, usize)> = Vec::new();
        let mut queries: Vec<Vec<u8>> = Vec::new();
        for (index, dir) in level.iter_mut().enumerate() {
            let here = abs(top, &dir.raw);
            let mut entries: Vec<(Vec<u8>, fs::FileType)> = Vec::new();
            for entry in fs::read_dir(&here).map_err(|e| format!("{}: {e}", here.display()))? {
                let entry = entry.map_err(|e| format!("{}: {e}", here.display()))?;
                let kind = entry
                    .file_type()
                    .map_err(|e| format!("{}: {e}", entry.path().display()))?;
                entries.push((entry.file_name().into_vec(), kind));
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, kind) in entries {
                if name == RULES.nested_checkout.as_bytes() {
                    continue;
                }
                let raw = join_raw(&dir.raw, &name);
                let manifest = RULES.manifests.iter().find(|m| m.name.as_bytes() == name);
                // A symlink to a directory is reported, never followed (the
                // target is only stat'ed).
                let symlinked_dir = kind.is_symlink()
                    && manifest.is_none()
                    && fs::metadata(abs(top, &raw)).is_ok_and(|m| m.is_dir());
                if kind.is_dir() || symlinked_dir {
                    let nested = kind.is_dir()
                        && fs::symlink_metadata(abs(top, &raw).join(RULES.nested_checkout)).is_ok();
                    children.push(Child {
                        parent: index,
                        scan: Scan {
                            raw,
                            node: Dir {
                                path: join_shown(&dir.node.path, &encode(&name)),
                                depth: dir.node.depth + 1,
                                symlink: symlinked_dir,
                                nested_checkout: nested,
                                ..Dir::default()
                            },
                        },
                    });
                    continue;
                }
                let Some(manifest) = manifest else {
                    continue;
                };
                let content = if kind.is_symlink() {
                    Content::Symlink
                } else if !kind.is_file() {
                    Content::Unreadable(RULES.not_regular_error.to_owned())
                } else if manifest.read {
                    read_manifest(&abs(top, &raw))
                } else {
                    Content::Present
                };
                file_slots.push((index, dir.node.files.len()));
                queries.push(raw);
                dir.node.files.push(File {
                    name: manifest.name.to_owned(),
                    content,
                });
            }
        }
        // Ignore status first (the parent's manifests decide ownership), then
        // the full skip decision.
        let unskipped = |c: &Child, level: &[Scan]| {
            detect::skip_reason(&c.scan.node, Some(&level[c.parent].node), max_depth).is_none()
        };
        let dir_queries: Vec<usize> = (0..children.len())
            .filter(|i| unskipped(&children[*i], &level))
            .collect();
        queries.extend(dir_queries.iter().map(|i| children[*i].scan.raw.clone()));
        let ignored = git.ignored(top, &queries)?;
        for (slot, flag) in file_slots.iter().zip(&ignored) {
            if *flag {
                level[slot.0].node.files[slot.1].content = Content::Ignored;
            }
        }
        for (i, flag) in dir_queries.iter().zip(&ignored[file_slots.len()..]) {
            children[*i].scan.node.ignored = *flag;
        }
        let walk: Vec<bool> = children.iter().map(|c| unskipped(c, &level)).collect();
        tree.dirs.extend(level.into_iter().map(|s| s.node));
        let mut next = Vec::new();
        for (child, walk) in children.into_iter().zip(walk) {
            if walk {
                next.push(child.scan);
            } else {
                tree.dirs.push(child.scan.node);
            }
        }
        level = next;
    }
    Ok(tree)
}

fn text_report(report: &Report) -> String {
    let mut out = format!(
        "stack detect: max depth {}, rules {}\n",
        report.max_depth, report.detect_rules_digest
    );
    if report.candidates.is_empty() {
        out.push_str("  no candidates (no stack signals)\n");
    }
    for c in &report.candidates {
        let signals: Vec<String> = c
            .signals
            .iter()
            .map(|s| format!("{} [{}]", s.path, s.rule))
            .collect();
        let confidence = match c.confidence {
            detect::Confidence::Exact => "exact",
            detect::Confidence::Ambiguous => "ambiguous",
            detect::Confidence::Error => "error",
        };
        out.push_str(&format!(
            "  {}  {}  {}  {}",
            c.root,
            c.profile.as_deref().unwrap_or("-"),
            confidence,
            signals.join(", ")
        ));
        if let Some(error) = &c.error {
            out.push_str(&format!("  ({error})"));
        }
        out.push('\n');
    }
    if !report.skipped.is_empty() {
        out.push_str("skipped:\n");
        for s in &report.skipped {
            let reason = match s.reason {
                detect::SkipReason::Depth => "depth",
                detect::SkipReason::Ignored => "ignored",
                detect::SkipReason::Fixed => "fixed",
            };
            out.push_str(&format!("  {} ({reason})\n", s.path));
        }
    }
    out
}

/// The detection report of the checkout `top` (the same scan and rules as
/// `af stack detect`; `start` consumes it as a proposal, §7.1).
pub fn detect_at(top: &Path, leader: &Path, git: &Path, max_depth: u32) -> Result<Report, String> {
    let git = Git {
        binary: git.to_path_buf(),
        leader: leader.to_path_buf(),
    };
    let tree = scan(top, max_depth, &git)?;
    Ok(detect::detect(&tree, max_depth))
}

/// `af stack detect …`: (stdout, exit code) or (stderr message, exit code).
pub fn detect_command(args: &[String]) -> Result<(String, u8), (String, u8)> {
    let opts = parse(args).map_err(|e| (format!("stack detect: {e}\n{USAGE}"), 2))?;
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let location = af_git::locate(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let leader = af_install::target::leader_of(&location.common).ok_or_else(|| {
        (
            format!("{}: no leader checkout", location.common.display()),
            2,
        )
    })?;
    let record = match af_install::self_installation() {
        Some(af_install::kitjson::Installed::Present(record)) => record,
        _ => {
            return Err((
                "stack detect runs from the installed kit binary; run `af install` first"
                    .to_owned(),
                2,
            ));
        }
    };
    let binary = record.toolchain_path("git").ok_or_else(|| {
        (
            "git is not pinned in kit.json (toolchain.git); rerun `af install` with git on PATH"
                .to_owned(),
            2,
        )
    })?;
    let git = Git { binary, leader };
    let tree = scan(&location.top, opts.max_depth, &git).map_err(|e| (e, 1))?;
    let report = detect::detect(&tree, opts.max_depth);
    let text = if opts.json {
        let mut line = serde_json::to_string(&report).expect("report serialises");
        line.push('\n');
        line
    } else {
        text_report(&report)
    };
    Ok((text, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn options_are_exact_and_bounded() {
        assert_eq!(
            parse(&words(&[])),
            Ok(Options {
                json: false,
                max_depth: DEFAULT_MAX_DEPTH
            })
        );
        assert_eq!(
            parse(&words(&["--max-depth", "0", "--json"])),
            Ok(Options {
                json: true,
                max_depth: 0
            })
        );
        for bad in [
            &["--max-depth"][..],
            &["--max-depth", "+1"],
            &["--max-depth", "65"],
            &["--max-depth", ""],
            &["--json", "--json"],
            &["--js"],
            &["--root", "."],
        ] {
            assert!(parse(&words(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn path_components_escape_invalid_bytes_and_percent_only() {
        assert_eq!(encode(b"caf\xe9"), "caf%E9");
        assert_eq!(encode(b"100%"), "100%25");
        assert_eq!(encode("한글".as_bytes()), "한글");
        assert_eq!(encode(b"a b"), "a b");
    }

    #[test]
    fn every_profile_the_rules_name_is_in_the_builtin_catalog() {
        let catalog = af_install::install::catalog_profiles();
        for profile in detect::profiles() {
            assert!(catalog.iter().any(|c| c == profile), "{profile}");
        }
    }
}
