use std::collections::BTreeSet;
use std::ops::Range;

use super::lexer::{Kind, Token, tokenize};
use super::scan::{matching_brace, scan_source};
use super::table::TokenTable;

const THEME_PATH: [&str; 2] = ["crate", "theme"];
const QUALIFIED_PREFIX: &str = "crate::theme::";

#[derive(Debug, Clone, PartialEq)]
pub struct Substitution {
    pub line: usize,
    pub range: Range<usize>,
    pub before: String,
    pub after: String,
    pub token: String,
    pub value: f32,
}

pub fn plan_source(src: &str, table: &TokenTable) -> Result<Vec<Substitution>, String> {
    let tokens = tokenize(src);
    let imported = imported_theme_modules(src, &tokens);
    let nested = inline_module_ranges(src, &tokens);
    let mut plan = Vec::new();
    for site in scan_source(src, table).px_literals {
        if !site.resolution.class.substitutable() || site.negative {
            continue;
        }
        let Some(token) = site.resolution.token.clone() else {
            continue;
        };
        let token_value = table
            .value_of(&token)
            .ok_or_else(|| format!("token `{token}` is not in the theme table"))?;
        if token_value.to_bits() != site.value.to_bits() {
            return Err(format!(
                "line {}: `{token}` = {token_value} differs from literal {}",
                site.line, site.value
            ));
        }
        let root = token.split("::").next().unwrap_or_default();
        let at_file_scope = !nested.iter().any(|r| r.contains(&site.literal.start));
        let after = if at_file_scope && imported.contains(root) {
            token.clone()
        } else {
            format!("{QUALIFIED_PREFIX}{token}")
        };
        plan.push(Substitution {
            line: site.line,
            before: src[site.literal.clone()].to_string(),
            range: site.literal,
            after,
            token,
            value: site.value,
        });
    }
    Ok(plan)
}

pub fn apply_plan(src: &str, plan: &[Substitution]) -> String {
    let mut out = String::with_capacity(src.len());
    let mut cursor = 0usize;
    for sub in plan {
        out.push_str(&src[cursor..sub.range.start]);
        out.push_str(&sub.after);
        cursor = sub.range.end;
    }
    out.push_str(&src[cursor..]);
    out
}

fn imported_theme_modules(src: &str, tokens: &[Token]) -> BTreeSet<String> {
    let mut modules = BTreeSet::new();
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate() {
        if token.is_punct(src, "{") {
            depth += 1;
        } else if token.is_punct(src, "}") {
            depth = depth.saturating_sub(1);
        } else if depth == 0 && token.is_ident(src, "use") {
            collect_theme_use(src, &tokens[i + 1..], &mut modules);
        }
    }
    modules
}

fn collect_theme_use(src: &str, rest: &[Token], modules: &mut BTreeSet<String>) {
    let mut k = 0usize;
    for segment in THEME_PATH {
        let matches = rest.get(k).is_some_and(|t| t.is_ident(src, segment))
            && rest.get(k + 1).is_some_and(|t| t.is_punct(src, ":"))
            && rest.get(k + 2).is_some_and(|t| t.is_punct(src, ":"));
        if !matches {
            return;
        }
        k += 3;
    }
    let Some(head) = rest.get(k) else {
        return;
    };
    if head.kind == Kind::Ident {
        let is_plain = rest.get(k + 1).is_some_and(|t| t.is_punct(src, ";"));
        if is_plain {
            modules.insert(head.text(src).to_string());
        }
        return;
    }
    if !head.is_punct(src, "{") {
        return;
    }
    let mut depth = 0usize;
    for (offset, token) in rest[k..].iter().enumerate() {
        if token.is_punct(src, "{") {
            depth += 1;
            continue;
        }
        if token.is_punct(src, "}") {
            depth -= 1;
            if depth == 0 {
                return;
            }
            continue;
        }
        if depth != 1 || token.kind != Kind::Ident {
            continue;
        }
        let at = k + offset;
        let prev_ok = rest
            .get(at - 1)
            .is_some_and(|t| t.is_punct(src, "{") || t.is_punct(src, ","));
        let next_ok = rest
            .get(at + 1)
            .is_some_and(|t| t.is_punct(src, ",") || t.is_punct(src, "}"));
        if prev_ok && next_ok {
            modules.insert(token.text(src).to_string());
        }
    }
}

fn inline_module_ranges(src: &str, tokens: &[Token]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for i in 0..tokens.len() {
        let is_inline_mod = tokens[i].is_ident(src, "mod")
            && tokens.get(i + 1).is_some_and(|t| t.kind == Kind::Ident)
            && tokens.get(i + 2).is_some_and(|t| t.is_punct(src, "{"));
        if !is_inline_mod {
            continue;
        }
        if let Some(close) = matching_brace(src, tokens, i + 2) {
            ranges.push(tokens[i + 2].start..tokens[close].end);
        }
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEME: &str = "pub mod space {\n    pub const S2U: f32 = 8.0;\n}\npub mod radius {\n    pub const SM: f32 = 7.0;\n}\n";

    fn rewrite(src: &str) -> String {
        let table = TokenTable::parse(THEME).expect("theme");
        apply_plan(src, &plan_source(src, &table).expect("plan"))
    }

    #[test]
    fn rewrites_wrapped_argument_with_trailing_comma() {
        let src = "use crate::theme::{radius, space};\nfn f() {\n    div().gap(\n        px(8.0),\n    );\n}\n";
        let expected = "use crate::theme::{radius, space};\nfn f() {\n    div().gap(\n        px(space::S2U),\n    );\n}\n";
        assert_eq!(rewrite(src), expected);
    }

    #[test]
    fn qualifies_tokens_unless_imported_at_file_scope() {
        let src = "use crate::theme::space;\nfn f() {\n    use crate::theme::radius;\n    div().gap(px(8.0)).rounded(px(7.0));\n}\n";
        let expected = "use crate::theme::space;\nfn f() {\n    use crate::theme::radius;\n    div().gap(px(space::S2U)).rounded(px(crate::theme::radius::SM));\n}\n";
        assert_eq!(rewrite(src), expected);

        let grouped =
            "use crate::theme::{space::S2U, radius as r};\nfn f() {\n    div().gap(px(8.0));\n}\n";
        assert!(rewrite(grouped).contains("px(crate::theme::space::S2U)"));
    }
}
