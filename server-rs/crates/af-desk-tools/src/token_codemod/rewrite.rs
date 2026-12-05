use std::collections::BTreeSet;
use std::ops::Range;

use super::imports::{ImportEdit, file_scope_uses, import_edit, imported_modules};
use super::lexer::{Kind, Token, tokenize};
use super::scan::{matching_brace, scan_source};
use super::table::TokenTable;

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

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub substitutions: Vec<Substitution>,
    pub import: Option<ImportEdit>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.substitutions.is_empty() && self.import.is_none()
    }
}

struct Candidate {
    line: usize,
    range: Range<usize>,
    token: String,
    value: f32,
    at_file_scope: bool,
}

pub fn plan_source(src: &str, table: &TokenTable) -> Result<Plan, String> {
    let tokens = tokenize(src);
    let uses = file_scope_uses(src, &tokens);
    let imported = imported_modules(&uses, false);
    let conditional = imported_modules(&uses, true);
    let nested = inline_module_ranges(src, &tokens);
    let mut candidates = Vec::new();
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
        candidates.push(Candidate {
            line: site.line,
            at_file_scope: !nested.iter().any(|r| r.contains(&site.literal.start)),
            range: site.literal,
            token,
            value: site.value,
        });
    }
    let needed: BTreeSet<String> = candidates
        .iter()
        .filter(|c| c.at_file_scope)
        .map(|c| root_module(&c.token).to_string())
        .filter(|root| !imported.contains(root) && !conditional.contains(root))
        .collect();
    let import = if needed.is_empty() {
        None
    } else {
        import_edit(src, &uses, &needed)
    };
    let short_ok =
        |root: &str| imported.contains(root) || (import.is_some() && needed.contains(root));
    let substitutions = candidates
        .into_iter()
        .map(|c| {
            let after = if c.at_file_scope && short_ok(root_module(&c.token)) {
                c.token.clone()
            } else {
                format!("{QUALIFIED_PREFIX}{}", c.token)
            };
            Substitution {
                line: c.line,
                before: src[c.range.clone()].to_string(),
                range: c.range,
                after,
                token: c.token,
                value: c.value,
            }
        })
        .collect();
    Ok(Plan {
        substitutions,
        import,
    })
}

fn root_module(token: &str) -> &str {
    token.split("::").next().unwrap_or_default()
}

pub fn apply_plan(src: &str, plan: &Plan) -> String {
    let mut edits: Vec<(&Range<usize>, &str)> = plan
        .substitutions
        .iter()
        .map(|s| (&s.range, s.after.as_str()))
        .collect();
    if let Some(import) = &plan.import {
        edits.push((&import.range, import.after.as_str()));
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    let mut out = String::with_capacity(src.len());
    let mut cursor = 0usize;
    for (range, text) in edits {
        out.push_str(&src[cursor..range.start]);
        out.push_str(text);
        cursor = range.end;
    }
    out.push_str(&src[cursor..]);
    out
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
    fn adds_missing_modules_to_the_file_scope_theme_import() {
        let src = "use crate::theme::space;\nfn f() {\n    use crate::theme::radius;\n    div().gap(px(8.0)).rounded(px(7.0));\n}\n";
        let expected = "use crate::theme::{radius, space};\nfn f() {\n    use crate::theme::radius;\n    div().gap(px(space::S2U)).rounded(px(radius::SM));\n}\n";
        assert_eq!(rewrite(src), expected);

        let grouped = "use crate::theme::{ThemePalette, radius as r};\nfn f() {\n    div().gap(px(8.0));\n}\n";
        let expected = "use crate::theme::{ThemePalette, radius as r, space};\nfn f() {\n    div().gap(px(space::S2U));\n}\n";
        assert_eq!(rewrite(grouped), expected);
    }

    #[test]
    fn inserts_a_sorted_theme_import_when_none_exists() {
        let src = "use gpui::px;\n\nuse crate::state::Model;\nuse crate::ui_components::chip;\n\nfn f() {\n    div().gap(px(8.0)).rounded(px(7.0));\n}\n";
        let expected = "use gpui::px;\n\nuse crate::state::Model;\nuse crate::theme::{radius, space};\nuse crate::ui_components::chip;\n\nfn f() {\n    div().gap(px(space::S2U)).rounded(px(radius::SM));\n}\n";
        assert_eq!(rewrite(src), expected);

        let no_crate_use = "use gpui::px;\n\nfn f() {\n    div().gap(px(8.0));\n}\n";
        let expected = "use gpui::px;\n\nuse crate::theme::space;\n\nfn f() {\n    div().gap(px(space::S2U));\n}\n";
        assert_eq!(rewrite(no_crate_use), expected);
    }

    #[test]
    fn conditional_imports_do_not_count_and_test_items_are_left_alone() {
        let src = "#[cfg(test)]\nuse crate::theme::space;\nuse crate::theme::radius;\n\nfn f() {\n    div().gap(px(8.0));\n}\n\n#[cfg(test)]\nfn helper() {\n    div().gap(px(8.0));\n}\n";
        let expected = "#[cfg(test)]\nuse crate::theme::space;\nuse crate::theme::radius;\n\nfn f() {\n    div().gap(px(crate::theme::space::S2U));\n}\n\n#[cfg(test)]\nfn helper() {\n    div().gap(px(8.0));\n}\n";
        assert_eq!(rewrite(src), expected);
    }

    #[test]
    fn precise_capture_bounds_are_not_use_items() {
        let src = "use gpui::px;\n\nfn f<'a>() -> impl Styled + use<'a> {\n    let x = 1;\n    div().gap(px(8.0))\n}\n";
        let expected = "use gpui::px;\n\nuse crate::theme::space;\n\nfn f<'a>() -> impl Styled + use<'a> {\n    let x = 1;\n    div().gap(px(space::S2U))\n}\n";
        assert_eq!(rewrite(src), expected);
    }

    #[test]
    fn public_imports_count_and_restricted_visibility_keeps_its_cfg() {
        let reexported = "pub use crate::theme::space;\n\nfn f() {\n    div().gap(px(8.0));\n}\n";
        let expected =
            "pub use crate::theme::space;\n\nfn f() {\n    div().gap(px(space::S2U));\n}\n";
        assert_eq!(rewrite(reexported), expected);

        let gated = "#[cfg(test)]\npub(crate) use crate::theme::space;\nuse crate::theme::radius;\n\nfn f() {\n    div().gap(px(8.0));\n}\n";
        let expected = "#[cfg(test)]\npub(crate) use crate::theme::space;\nuse crate::theme::radius;\n\nfn f() {\n    div().gap(px(crate::theme::space::S2U));\n}\n";
        assert_eq!(rewrite(gated), expected);
    }

    #[test]
    fn new_import_goes_above_the_next_items_attributes() {
        let src = "#[allow(unused_imports)]\nuse crate::ui_components::chip;\nuse crate::zeta::Zeta;\n\nfn f() {\n    div().gap(px(8.0));\n}\n";
        let expected = "use crate::theme::space;\n#[allow(unused_imports)]\nuse crate::ui_components::chip;\nuse crate::zeta::Zeta;\n\nfn f() {\n    div().gap(px(space::S2U));\n}\n";
        assert_eq!(rewrite(src), expected);
    }

    #[test]
    fn inline_modules_get_qualified_paths() {
        let src = "use crate::theme::space;\nmod inner {\n    fn f() {\n        div().gap(px(8.0));\n    }\n}\n";
        let expected = "use crate::theme::space;\nmod inner {\n    fn f() {\n        div().gap(px(crate::theme::space::S2U));\n    }\n}\n";
        assert_eq!(rewrite(src), expected);
    }
}
