mod fixtures;
mod registry;
mod rules;
mod runner;
mod selftest;
mod static_layer;
mod tree;

use crate::theme::ThemeMode;
use registry::{GalleryEntry, Viewport};

const USAGE: &str = "usage: desk-gpui --gallery <check|list|static|selftest> [--only <pattern>] [--viewport <W>x<H>] [--theme dark|light] [--json <path>]";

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
    Check,
    List,
    Static,
    Selftest,
}

pub fn dispatch(args: &[String]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    if first != "--gallery" {
        return None;
    }
    Some(match parse(rest) {
        Ok((Command::Check, selection)) => runner::check(selection),
        Ok((Command::List, selection)) => runner::list(&selection),
        Ok((Command::Static, _)) => static_layer::check(),
        Ok((Command::Selftest, _)) => selftest::run(),
        Err(message) => {
            eprintln!("gallery: {message}");
            eprintln!("{USAGE}");
            2
        }
    })
}

fn parse(args: &[String]) -> Result<(Command, Selection), String> {
    let mut iter = args.iter();
    let command = match iter.next().map(String::as_str) {
        Some("check") => Command::Check,
        Some("list") => Command::List,
        Some("static") => Command::Static,
        Some("selftest") => Command::Selftest,
        Some(other) => return Err(format!("unknown command `{other}`")),
        None => return Err("missing command".to_string()),
    };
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
    Ok((command, selection))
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

fn glob_match(pattern: &str, text: &str) -> bool {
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
        let Ok((command, selection)) = parse(&args(&[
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
        assert!(matches!(command, Command::Check));
        assert_eq!(selection.only.as_deref(), Some("bots.chat/*"));
        let viewport = selection.viewport.map(|v| (v.width, v.height));
        assert_eq!(viewport, Some((1024.0, 700.0)));
        assert_eq!(selection.theme, Some(ThemeMode::Light));
        assert_eq!(selection.json_out.as_deref(), Some("tree.json"));
        assert!(matches!(parse(&args(&["list"])), Ok((Command::List, _))));
        assert!(matches!(
            parse(&args(&["static"])),
            Ok((Command::Static, _))
        ));
        assert!(matches!(
            parse(&args(&["selftest"])),
            Ok((Command::Selftest, _))
        ));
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
        ] {
            assert!(parse(&args(bad)).is_err(), "accepted {bad:?}");
        }
    }
}
