mod coords;
mod fixtures;
mod registry;
mod rules;
mod runner;
mod selftest;
mod sheet;
mod static_layer;
mod tree;

use std::path::PathBuf;

use crate::theme::ThemeMode;
use coords::KeyFilter;
use registry::{GalleryEntry, Viewport};
use sheet::DiffArgs;

const USAGE: &str = "usage: desk-gpui --gallery <check|list|static|selftest|diff> [--only <pattern>] [--viewport <W>x<H>] [--theme dark|light] [--json <path>]";

pub struct Selection {
    pub only: Option<String>,
    pub viewport: Option<Viewport>,
    pub theme: Option<ThemeMode>,
    pub json_out: Option<String>,
}

impl Selection {
    pub fn entry_matches(&self, entry: &GalleryEntry) -> bool {
        let Some(pattern) = self.only.as_deref() else {
            return true;
        };
        glob_match(pattern, &entry.name())
            || (!pattern.contains('/') && glob_match(pattern, entry.screen.key()))
    }

    pub fn viewport_matches(&self, viewport: Viewport) -> bool {
        self.viewport.is_none_or(|wanted| wanted == viewport)
    }

    pub fn theme_matches(&self, theme: ThemeMode) -> bool {
        self.theme.is_none_or(|wanted| wanted == theme)
    }
}

enum Command {
    Check(Selection),
    List(Selection),
    Static,
    Selftest,
    Diff(DiffArgs),
}

pub fn dispatch(args: &[String]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    if first != "--gallery" {
        return None;
    }
    Some(match parse(rest) {
        Ok(Command::Check(selection)) => runner::check(selection),
        Ok(Command::List(selection)) => runner::list(&selection),
        Ok(Command::Static) => static_layer::check(),
        Ok(Command::Selftest) => selftest::run(),
        Ok(Command::Diff(diff_args)) => sheet::run_diff(diff_args),
        Err(message) => {
            eprintln!("gallery: {message}");
            eprintln!("{USAGE}");
            2
        }
    })
}

fn parse(args: &[String]) -> Result<Command, String> {
    let mut iter = args.iter();
    let sub = iter.next().map(String::as_str);
    match sub {
        Some("check") => Ok(Command::Check(parse_selection(iter)?)),
        Some("list") => Ok(Command::List(parse_selection(iter)?)),
        Some("static") => {
            parse_selection(iter)?;
            Ok(Command::Static)
        }
        Some("selftest") => {
            parse_selection(iter)?;
            Ok(Command::Selftest)
        }
        Some("diff") => Ok(Command::Diff(parse_diff(iter)?)),
        Some(other) => Err(format!("unknown command `{other}`")),
        None => Err("missing command".to_string()),
    }
}

fn parse_selection<'a>(mut iter: impl Iterator<Item = &'a String>) -> Result<Selection, String> {
    let mut selection = Selection {
        only: None,
        viewport: None,
        theme: None,
        json_out: None,
    };
    while let Some(flag) = iter.next() {
        let value = iter
            .next()
            .ok_or_else(|| format!("`{flag}` needs a value"))?;
        match flag.as_str() {
            "--only" => selection.only = Some(value.clone()),
            "--json" => selection.json_out = Some(value.clone()),
            "--viewport" => selection.viewport = Some(parse_viewport(value)?),
            "--theme" => {
                selection.theme = Some(match value.as_str() {
                    "dark" => ThemeMode::Dark,
                    "light" => ThemeMode::Light,
                    other => return Err(format!("unknown theme `{other}`")),
                })
            }
            other => return Err(format!("unknown flag `{other}`")),
        }
    }
    Ok(selection)
}

fn parse_diff<'a>(mut iter: impl Iterator<Item = &'a String>) -> Result<DiffArgs, String> {
    let mut base_tree: Option<PathBuf> = None;
    let mut empty_base_list = false;
    let mut head_tree: Option<PathBuf> = None;
    let mut base_sha: Option<String> = None;
    let mut head_sha: Option<String> = None;
    let mut head_dirty = false;
    let mut macos_version: Option<String> = None;
    let mut scale: Option<f32> = None;
    let mut gpui_version: Option<String> = None;
    let mut sheet_dir: Option<PathBuf> = None;
    let mut hard_failures: usize = 0;
    let mut filter = KeyFilter::default();

    while let Some(flag) = iter.next() {
        if flag == "--head-dirty" {
            head_dirty = true;
            continue;
        }
        let value = iter
            .next()
            .ok_or_else(|| format!("`{flag}` needs a value"))?;
        match flag.as_str() {
            "--base-tree" | "--empty-base-list" if base_tree.is_none() => {
                empty_base_list = flag == "--empty-base-list";
                base_tree = Some(PathBuf::from(value));
            }
            "--head-tree" => head_tree = Some(PathBuf::from(value)),
            "--base-sha" => base_sha = Some(value.clone()),
            "--head-sha" => head_sha = Some(value.clone()),
            "--macos" => macos_version = Some(value.clone()),
            "--scale" => {
                let parsed = value
                    .parse::<f32>()
                    .map_err(|_| format!("scale `{value}` is not a number"))?;
                if !parsed.is_finite() || parsed <= 0.0 {
                    return Err(format!("scale `{value}` must be a finite positive number"));
                }
                scale = Some(parsed);
            }
            "--gpui" => gpui_version = Some(value.clone()),
            "--sheet-dir" => sheet_dir = Some(PathBuf::from(value)),
            "--hard-failures" => {
                hard_failures = value
                    .parse::<usize>()
                    .map_err(|_| format!("hard-failures `{value}` is not a number"))?;
            }
            "--only" => {
                if value != "*" {
                    filter.only = Some(value.clone());
                }
            }
            "--viewport" => {
                let vp = parse_viewport(value)?;
                filter.viewport = Some((vp.width, vp.height));
            }
            "--theme" => match value.as_str() {
                "dark" | "light" => filter.theme = Some(value.clone()),
                other => return Err(format!("unknown theme `{other}`")),
            },
            other => return Err(format!("unknown flag `{other}`")),
        }
    }

    Ok(DiffArgs {
        base_tree: base_tree.ok_or("diff requires --base-tree")?,
        empty_base_list,
        head_tree: head_tree.ok_or("diff requires --head-tree")?,
        base_sha: base_sha.ok_or("diff requires --base-sha")?,
        head_sha: head_sha.ok_or("diff requires --head-sha")?,
        head_dirty,
        macos_version: macos_version.ok_or("diff requires --macos")?,
        scale: scale.ok_or("diff requires --scale")?,
        gpui_version: gpui_version.ok_or("diff requires --gpui")?,
        sheet_dir: sheet_dir.ok_or("diff requires --sheet-dir")?,
        hard_failures,
        filter,
    })
}

fn parse_viewport(value: &str) -> Result<Viewport, String> {
    let (width, height) = value
        .split_once('x')
        .ok_or_else(|| format!("viewport `{value}` is not <W>x<H>"))?;
    let width = width
        .parse::<f32>()
        .map_err(|_| format!("viewport width `{width}` is not a number"))?;
    let height = height
        .parse::<f32>()
        .map_err(|_| format!("viewport height `{height}` is not a number"))?;
    Ok(Viewport { width, height })
}

pub(super) fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::{Command, glob_match, parse};
    use crate::theme::ThemeMode;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    #[test]
    fn glob_matches_wildcards() {
        assert!(glob_match("*", "bots.chat/typical"));
        assert!(glob_match("bots.chat/*", "bots.chat/typical"));
        assert!(glob_match("*/long-*", "project.header/long-branch"));
        assert!(glob_match(
            "thread.composer/send-failed",
            "thread.composer/send-failed"
        ));
    }

    #[test]
    fn glob_rejects_non_matches() {
        assert!(!glob_match("bots.chat/*", "thread.composer/typical"));
        assert!(!glob_match("bots.chat", "bots.chat/typical"));
        assert!(!glob_match("*/dense", "bots.chat/dense-ko"));
        assert!(!glob_match("", "bots.chat"));
    }

    #[test]
    fn parse_reads_command_and_selection() {
        let Ok(Command::Check(selection)) = parse(&args(&[
            "check",
            "--only",
            "bots.chat/*",
            "--viewport",
            "1024x700",
            "--theme",
            "light",
            "--json",
            "tree.json",
        ])) else {
            panic!("valid arguments were rejected");
        };
        assert_eq!(selection.only.as_deref(), Some("bots.chat/*"));
        let viewport = selection.viewport.map(|v| (v.width, v.height));
        assert_eq!(viewport, Some((1024.0, 700.0)));
        assert_eq!(selection.theme, Some(ThemeMode::Light));
        assert_eq!(selection.json_out.as_deref(), Some("tree.json"));
        assert!(matches!(parse(&args(&["list"])), Ok(Command::List(_))));
        assert!(matches!(parse(&args(&["static"])), Ok(Command::Static)));
        assert!(matches!(parse(&args(&["selftest"])), Ok(Command::Selftest)));
        let Ok(Command::Diff(diff)) = parse(&args(&[
            "diff",
            "--base-tree",
            "base.json",
            "--head-tree",
            "head.json",
            "--base-sha",
            "aaa",
            "--head-sha",
            "bbb",
            "--macos",
            "27.2.1",
            "--scale",
            "2",
            "--gpui",
            "0.2.2",
            "--sheet-dir",
            "sheet",
            "--head-dirty",
            "--hard-failures",
            "1",
            "--only",
            "settings.general/*",
        ])) else {
            panic!("valid diff arguments were rejected");
        };
        assert!(diff.head_dirty);
        assert_eq!(diff.hard_failures, 1);
        assert_eq!(diff.filter.only.as_deref(), Some("settings.general/*"));
    }

    #[test]
    fn parse_rejects_bad_arguments() {
        for bad in [
            &[][..],
            &["paint"][..],
            &["check", "--only"][..],
            &["check", "--json"][..],
            &["check", "--viewport", "1024"][..],
            &["check", "--viewport", "wide x700"][..],
            &["check", "--theme", "blue"][..],
            &["check", "--zoom", "2"][..],
            &["diff"][..],
            &["diff", "--base-tree", "base.json"][..],
        ] {
            assert!(parse(&args(bad)).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn parse_diff_rejects_non_positive_or_non_finite_scale() {
        for bad_scale in ["0", "-2", "NaN", "inf", "-inf"] {
            let result = parse(&args(&[
                "diff",
                "--base-tree",
                "base.json",
                "--head-tree",
                "head.json",
                "--base-sha",
                "aaa",
                "--head-sha",
                "bbb",
                "--macos",
                "27.2.1",
                "--scale",
                bad_scale,
                "--gpui",
                "0.2.2",
                "--sheet-dir",
                "sheet",
            ]));
            assert!(result.is_err(), "accepted scale `{bad_scale}`");
        }
    }
}
