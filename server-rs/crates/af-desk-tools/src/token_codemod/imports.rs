use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;

use super::lexer::{Kind, Token, attributes_before, is_cfg_attribute, tokenize};

const THEME_PREFIX: &str = "crate::theme::";
const CRATE_PREFIX: &str = "crate::";
const SELF_ITEM: &str = "self";
const ONE_LINE_MAX: usize = 98;
const BLOCK_LINE_MAX: usize = 99;
const BLOCK_INDENT: &str = "    ";

#[derive(Debug, Clone, PartialEq)]
pub struct UseStmt {
    pub range: Range<usize>,
    pub item_start: usize,
    pub line: usize,
    pub path: String,
    pub conditional: bool,
    pub public: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportEdit {
    pub line: usize,
    pub range: Range<usize>,
    pub after: String,
    pub added: Vec<String>,
}

pub fn file_scope_uses(src: &str, tokens: &[Token]) -> Vec<UseStmt> {
    let mut uses = Vec::new();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < tokens.len() {
        let token = tokens[i];
        if token.is_punct(src, "{") {
            depth += 1;
        } else if token.is_punct(src, "}") {
            depth = depth.saturating_sub(1);
        } else if depth == 0
            && token.is_ident(src, "use")
            && let Some(visibility_start) = use_item_start(src, tokens, i)
        {
            let Some(semi) = (i..tokens.len()).find(|k| tokens[*k].is_punct(src, ";")) else {
                break;
            };
            let attributes = attributes_before(src, tokens, visibility_start);
            let conditional = attributes
                .iter()
                .any(|body| is_cfg_attribute(src, &tokens[body.clone()]));
            let first = attributes
                .last()
                .map_or(visibility_start, |body| body.start - 2);
            uses.push(UseStmt {
                range: token.start..tokens[semi].end,
                item_start: tokens[first].start,
                line: token.line,
                path: join_tokens(src, &tokens[i + 1..semi]),
                conditional,
                public: visibility_start != i,
            });
            i = semi + 1;
            continue;
        }
        i += 1;
    }
    uses
}

fn use_item_start(src: &str, tokens: &[Token], use_at: usize) -> Option<usize> {
    let Some(prev) = use_at.checked_sub(1) else {
        return Some(use_at);
    };
    let before = tokens[prev];
    if before.is_ident(src, "pub") {
        return Some(prev);
    }
    if before.is_punct(src, ")") {
        let mut depth = 0usize;
        for k in (0..=prev).rev() {
            if tokens[k].is_punct(src, ")") {
                depth += 1;
            } else if tokens[k].is_punct(src, "(") {
                depth -= 1;
                if depth == 0 {
                    return k.checked_sub(1).filter(|v| tokens[*v].is_ident(src, "pub"));
                }
            }
        }
        return None;
    }
    [";", "}", "]"]
        .iter()
        .any(|p| before.is_punct(src, p))
        .then_some(use_at)
}

pub fn theme_items(stmt: &UseStmt) -> Option<Vec<String>> {
    let rest = stmt.path.strip_prefix(THEME_PREFIX)?;
    let Some(inner) = rest.strip_prefix('{').and_then(|r| r.strip_suffix('}')) else {
        return (!rest.contains('{')).then(|| vec![rest.to_string()]);
    };
    if inner.contains('{') {
        return None;
    }
    Some(
        inner
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

pub fn is_px_imported(uses: &[UseStmt]) -> bool {
    uses.iter().filter(|u| !u.conditional).any(|u| {
        let path = u.path.strip_prefix("::").unwrap_or(&u.path);
        if matches!(path, "gpui::px" | "gpui::*") {
            return true;
        }
        let Some(inner) = path
            .strip_prefix("gpui::{")
            .and_then(|rest| rest.strip_suffix('}'))
        else {
            return false;
        };
        top_level_comma_items(inner).any(|item| matches!(item, "px" | "*"))
    })
}

pub fn is_px_shadowed(src: &str, tokens: &[Token], uses: &[UseStmt]) -> bool {
    if uses
        .iter()
        .filter(|u| !u.conditional)
        .any(|u| use_path_shadows_px(&u.path))
    {
        return true;
    }
    let skipped = super::scan::test_item_ranges(src, tokens);
    let in_test = |offset: usize| skipped.iter().any(|r| r.contains(&offset));
    let mut in_let_pat = false;
    let mut i = 0usize;
    while i < tokens.len() {
        let token = tokens[i];
        if in_test(token.start) {
            i += 1;
            continue;
        }
        if token.is_ident(src, "use") && is_stmt_use(src, tokens, i) {
            let Some(semi) = (i..tokens.len()).find(|k| tokens[*k].is_punct(src, ";")) else {
                break;
            };
            let local_path = join_tokens(src, &tokens[i + 1..semi]);
            if use_path_shadows_px(&local_path) {
                return true;
            }
            i = semi + 1;
            continue;
        }
        if token.is_ident(src, "let") {
            in_let_pat = true;
            i += 1;
            continue;
        }
        if in_let_pat
            && (token.is_punct(src, "=")
                || token.is_punct(src, ";")
                || (token.is_punct(src, ":")
                    && !tokens.get(i + 1).is_some_and(|t| t.is_punct(src, ":"))))
        {
            in_let_pat = false;
        }
        if token.is_ident(src, "px") {
            let after_dot = i > 0 && tokens[i - 1].is_punct(src, ".");
            let after_colons =
                i >= 2 && tokens[i - 1].is_punct(src, ":") && tokens[i - 2].is_punct(src, ":");
            if !after_dot && !after_colons {
                if in_let_pat {
                    return true;
                }
                let prev_binds = i > 0
                    && ["mut", "fn", "const", "static", "ref", "as"]
                        .iter()
                        .any(|kw| tokens[i - 1].is_ident(src, kw));
                let next_single_colon = tokens.get(i + 1).is_some_and(|t| t.is_punct(src, ":"))
                    && !tokens.get(i + 2).is_some_and(|t| t.is_punct(src, ":"));
                let closure_param = i > 0
                    && tokens[i - 1].is_punct(src, "|")
                    && tokens
                        .get(i + 1)
                        .is_some_and(|t| t.is_punct(src, "|") || t.is_punct(src, ","));
                if prev_binds || next_single_colon || closure_param {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn is_stmt_use(src: &str, tokens: &[Token], use_at: usize) -> bool {
    let Some(prev) = use_at.checked_sub(1) else {
        return true;
    };
    let before = tokens[prev];
    before.is_ident(src, "pub")
        || before.is_punct(src, ";")
        || before.is_punct(src, "{")
        || before.is_punct(src, "}")
        || before.is_punct(src, "]")
}

fn use_path_shadows_px(raw_path: &str) -> bool {
    let path = raw_path.strip_prefix("::").unwrap_or(raw_path);
    let toks = tokenize(path);
    let has_as_px = toks
        .windows(2)
        .any(|w| w[0].is_ident(path, "as") && w[1].is_ident(path, "px"));
    if has_as_px {
        return true;
    }
    if path.starts_with("gpui::") {
        return false;
    }
    toks.iter().enumerate().any(|(idx, t)| {
        t.is_ident(path, "px") && !toks.get(idx + 1).is_some_and(|n| n.is_punct(path, ":"))
    })
}

fn top_level_comma_items(inner: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut items = Vec::new();
    for (idx, ch) in inner.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                let item = inner[start..idx].trim();
                if !item.is_empty() {
                    items.push(item);
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    let tail = inner[start..].trim();
    if !tail.is_empty() {
        items.push(tail);
    }
    items.into_iter()
}

pub fn imported_modules(uses: &[UseStmt], conditional: bool) -> BTreeSet<String> {
    uses.iter()
        .filter(|u| u.conditional == conditional)
        .filter_map(theme_items)
        .flatten()
        .filter(|item| item != SELF_ITEM && !item.contains("::") && !item.contains(' '))
        .collect()
}

pub fn import_edit(src: &str, uses: &[UseStmt], needed: &BTreeSet<String>) -> Option<ImportEdit> {
    let theme_uses: Vec<&UseStmt> = uses
        .iter()
        .filter(|u| !u.conditional && !u.public && u.path.starts_with(THEME_PREFIX))
        .collect();
    let added: Vec<String> = needed.iter().cloned().collect();
    if let Some(first) = theme_uses.first() {
        let mut items = theme_items(first)?;
        items.extend(added.iter().cloned());
        items.sort_by(|a, b| version_cmp(a, b));
        items.dedup();
        return Some(ImportEdit {
            line: first.line,
            range: first.range.clone(),
            after: render_theme_use(&items),
            added,
        });
    }
    let text = render_theme_use(&added);
    let new_path = format!("{THEME_PREFIX}{}", text_path(&added));
    let crate_block = crate_use_block(src, uses);
    let (at, insert) = match crate_block {
        Some(block) => match block
            .iter()
            .find(|u| path_cmp(&u.path, &new_path) == Ordering::Greater)
        {
            Some(next) => (*next, format!("{text}\n")),
            None => (*block.last()?, format!("\n{text}")),
        },
        None => (
            uses.iter().rev().find(|u| !u.conditional)?,
            format!("\n\n{text}"),
        ),
    };
    let position = if insert.ends_with('\n') {
        at.item_start
    } else {
        at.range.end
    };
    Some(ImportEdit {
        line: at.line,
        range: position..position,
        after: insert,
        added,
    })
}

fn crate_use_block<'a>(src: &str, uses: &'a [UseStmt]) -> Option<Vec<&'a UseStmt>> {
    let first = uses
        .iter()
        .position(|u| !u.conditional && !u.public && u.path.starts_with(CRATE_PREFIX))?;
    let mut block = vec![&uses[first]];
    for pair in uses[first..].windows(2) {
        let gap = &src[pair[0].range.end..pair[1].item_start];
        let separate = pair[1].conditional || pair[1].public;
        if separate || gap.matches('\n').count() > 1 || !gap.trim().is_empty() {
            break;
        }
        block.push(&pair[1]);
    }
    Some(block)
}

fn text_path(items: &[String]) -> String {
    match items {
        [one] => one.clone(),
        many => format!("{{{}}}", many.join(",")),
    }
}

pub fn render_theme_use(items: &[String]) -> String {
    if let [one] = items {
        return format!("use {THEME_PREFIX}{one};");
    }
    let one_line = format!("use {THEME_PREFIX}{{{}}};", items.join(", "));
    if one_line.len() <= ONE_LINE_MAX {
        return one_line;
    }
    let mut out = format!("use {THEME_PREFIX}{{\n");
    let mut line = String::new();
    for item in items {
        let candidate = if line.is_empty() {
            format!("{BLOCK_INDENT}{item},")
        } else {
            format!("{line} {item},")
        };
        if candidate.len() > BLOCK_LINE_MAX && !line.is_empty() {
            out.push_str(&line);
            out.push('\n');
            line = format!("{BLOCK_INDENT}{item},");
        } else {
            line = candidate;
        }
    }
    out.push_str(&line);
    out.push_str("\n};");
    out
}

fn join_tokens(src: &str, tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut prev_word = false;
    for token in tokens {
        let word = matches!(token.kind, Kind::Ident | Kind::Number);
        if word && prev_word {
            out.push(' ');
        }
        out.push_str(token.text(src));
        prev_word = word;
    }
    out.replace(',', ", ")
}

fn path_cmp(a: &str, b: &str) -> Ordering {
    let left: Vec<&str> = a.split("::").collect();
    let right: Vec<&str> = b.split("::").collect();
    for (x, y) in left.iter().zip(&right) {
        let ord = match (x.starts_with('{'), y.starts_with('{')) {
            (false, true) => Ordering::Less,
            (true, false) => Ordering::Greater,
            _ => version_cmp(x, y),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    left.len().cmp(&right.len())
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Chunk {
    Number(u64, usize),
    Text(Vec<u32>),
}

fn chunks(text: &str) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            let mut digits = String::new();
            while let Some(&d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                digits.push(d);
                chars.next();
            }
            out.push(Chunk::Number(
                digits.parse().unwrap_or(u64::MAX),
                digits.len(),
            ));
        } else {
            let mut keys = Vec::new();
            while let Some(&t) = chars.peek().filter(|t| !t.is_ascii_digit()) {
                keys.push(if t == '_' { 0 } else { u32::from(t) + 1 });
                chars.next();
            }
            out.push(Chunk::Text(keys));
        }
    }
    out
}

pub fn version_cmp(a: &str, b: &str) -> Ordering {
    match (a == SELF_ITEM, b == SELF_ITEM) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    chunks(a).cmp(&chunks(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_items_like_rustfmt_version_sort() {
        let mut items: Vec<String> = [
            "space",
            "radius",
            "ThemePalette",
            "S10U",
            "S2U",
            "a_b",
            "aB",
            "ab",
            "_x",
            "AB",
            "A_b",
            "self",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        items.sort_by(|a, b| version_cmp(a, b));
        assert_eq!(
            items,
            vec![
                "self",
                "_x",
                "A_b",
                "AB",
                "S2U",
                "S10U",
                "ThemePalette",
                "a_b",
                "aB",
                "ab",
                "radius",
                "space"
            ]
        );
    }

    #[test]
    fn renders_one_line_until_width_then_mixed_block() {
        let short: Vec<String> = ["ThemePalette", "radius", "space"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            render_theme_use(&short),
            "use crate::theme::{ThemePalette, radius, space};"
        );
        let long: Vec<String> = [
            "ThemeMode",
            "ThemePalette",
            "danger_pill_colors",
            "primary_action_style",
            "radius",
            "spa",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            render_theme_use(&long),
            "use crate::theme::{\n    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius, spa,\n};"
        );
    }

    #[test]
    fn detects_unconditional_px_imports() {
        let parse = |src: &str| file_scope_uses(src, &tokenize(src));
        assert!(is_px_imported(&parse("use gpui::{Styled, div, px};")));
        assert!(is_px_imported(&parse("use gpui::{prelude::*, px};")));
        assert!(is_px_imported(&parse("use gpui::{sub::{a, b}, px};")));
        assert!(is_px_imported(&parse("use gpui::{sub::{a, b}, *};")));
        assert!(is_px_imported(&parse("use gpui::px;")));
        assert!(!is_px_imported(&parse("use super::*;")));
        assert!(!is_px_imported(&parse(
            "use gpui::{sub::{a, px, b}, Styled};"
        )));
        assert!(!is_px_imported(&parse("use gpui::{Styled, div};")));
        assert!(!is_px_imported(&parse("use gpui::prelude::*;")));
        assert!(!is_px_imported(&parse(
            "#[cfg(test)]\nuse gpui::px;\nuse gpui::div;"
        )));
    }

    #[test]
    fn detects_shadowed_px_bindings_and_non_gpui_imports() {
        let shadowed = |src: &str| {
            let tokens = tokenize(src);
            let uses = file_scope_uses(src, &tokens);
            is_px_shadowed(src, &tokens, &uses)
        };
        assert!(!shadowed(
            "use gpui::{Styled, div, px};\nfn f() { div().px(px(4.0)); }"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nuse other::px;\nfn f() {}"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nuse gpui::div as px;\nfn f() {}"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nfn f() { let px = 4.0; }"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nfn f() { let (a, px) = (1, 2); }"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nfn f(px: f32) { let _ = px; }"
        ));
        assert!(shadowed("use gpui::{Styled, div, px};\nfn px() {}"));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nconst px: f32 = 1.0;"
        ));
        assert!(shadowed(
            "use gpui::{Styled, div, px};\nfn f() { use other::{a, px}; }"
        ));
        assert!(!shadowed(
            "use gpui::{Styled, div, px};\n#[cfg(test)]\nfn t() { let px = 1.0; }"
        ));
    }
}
