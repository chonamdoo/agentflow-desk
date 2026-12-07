use std::collections::BTreeSet;
use std::ops::Range;

use super::imports::{
    ImportEdit, file_scope_uses, import_edit, imported_modules, is_px_imported, is_px_shadowed,
};
use super::lexer::{Kind, Token, tokenize};
use super::scan::{Resolution, matching_brace, scan_source};
use super::table::TokenTable;

const QUALIFIED_PREFIX: &str = "crate::theme::";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubstitutionKind {
    PxLiteral,
    Helper,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Substitution {
    pub kind: SubstitutionKind,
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
    method: Option<&'static str>,
    token: String,
    value: f32,
    at_file_scope: bool,
}

struct CandidateInput<'a> {
    line: usize,
    range: Range<usize>,
    method: Option<&'static str>,
    resolution: &'a Resolution,
    value: f32,
}

fn push_candidate(
    candidates: &mut Vec<Candidate>,
    table: &TokenTable,
    nested: &[Range<usize>],
    input: CandidateInput<'_>,
) -> Result<(), String> {
    if !input.resolution.class.substitutable() || input.value <= 0.0 {
        return Ok(());
    }
    let Some(token) = input.resolution.token.clone() else {
        return Ok(());
    };
    let token_value = table
        .value_of(&token)
        .ok_or_else(|| format!("token `{token}` is not in the theme table"))?;
    if token_value.to_bits() != input.value.to_bits() {
        return Err(format!(
            "line {}: `{token}` = {token_value} differs from literal {}",
            input.line, input.value
        ));
    }
    candidates.push(Candidate {
        line: input.line,
        at_file_scope: !nested.iter().any(|r| r.contains(&input.range.start)),
        range: input.range,
        method: input.method,
        token,
        value: input.value,
    });
    Ok(())
}

pub fn plan_source(src: &str, table: &TokenTable) -> Result<Plan, String> {
    let tokens = tokenize(src);
    let uses = file_scope_uses(src, &tokens);
    let imported = imported_modules(&uses, false);
    let conditional = imported_modules(&uses, true);
    let px_in_scope = is_px_imported(&uses) && !is_px_shadowed(src, &tokens, &uses);
    let nested = inline_module_ranges(src, &tokens);
    let scan = scan_source(src, table);
    let mut candidates = Vec::new();
    for site in scan.px_literals {
        if site.negative {
            continue;
        }
        push_candidate(
            &mut candidates,
            table,
            &nested,
            CandidateInput {
                line: site.line,
                range: site.literal,
                method: None,
                resolution: &site.resolution,
                value: site.value,
            },
        )?;
    }
    for helper in scan.helpers {
        push_candidate(
            &mut candidates,
            table,
            &nested,
            CandidateInput {
                line: helper.line,
                range: helper.range,
                method: Some(helper.method),
                resolution: &helper.resolution,
                value: helper.value,
            },
        )?;
    }
    candidates.sort_by_key(|c| (c.range.start, c.range.end));
    for pair in candidates.windows(2) {
        if pair[0].range.end > pair[1].range.start {
            return Err(format!(
                "line {}: overlapping substitutions at bytes {}..{} and {}..{}",
                pair[0].line,
                pair[0].range.start,
                pair[0].range.end,
                pair[1].range.start,
                pair[1].range.end
            ));
        }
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
            let expr = if c.at_file_scope && short_ok(root_module(&c.token)) {
                c.token.clone()
            } else {
                format!("{QUALIFIED_PREFIX}{}", c.token)
            };
            let (kind, after) = match c.method {
                Some(method) => {
                    let px_fn = if c.at_file_scope && px_in_scope {
                        "px"
                    } else {
                        "gpui::px"
                    };
                    (
                        SubstitutionKind::Helper,
                        format!("{method}({px_fn}({expr}))"),
                    )
                }
                None => (SubstitutionKind::PxLiteral, expr),
            };
            Substitution {
                kind,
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

    #[test]
    fn rewrites_p4_helpers_and_qualifies_px_when_unimported() {
        let full_theme = "pub mod space {\n    pub const S1_5U: f32 = 6.0;\n    pub const S2U: f32 = 8.0;\n    pub const S2_5U: f32 = 10.0;\n}\npub mod border {\n    pub const THICK: f32 = 2.0;\n}\npub mod radius {\n    pub const LG: f32 = 12.0;\n    pub mod legacy {\n        pub const R4: f32 = 4.0;\n        pub const R6: f32 = 6.0;\n        pub const R8: f32 = 8.0;\n    }\n}\npub mod type_scale {\n    pub const BODY: f32 = 14.0;\n    pub mod legacy {\n        pub const T12: f32 = 12.0;\n    }\n}\n";
        let table = TokenTable::parse(full_theme).expect("theme");
        let with_px = "use gpui::{Styled, div, px};\n\nfn f() {\n    div().p_2().px_2p5().gap_1p5().text_xs().text_sm().rounded_sm().rounded_md().rounded_lg().rounded_xl().border_l_2().text_lg().w_2();\n}\n";
        let expected_with_px = "use gpui::{Styled, div, px};\n\nuse crate::theme::{border, radius, space, type_scale};\n\nfn f() {\n    div().p(px(space::S2U)).px(px(space::S2_5U)).gap(px(space::S1_5U)).text_size(px(type_scale::legacy::T12)).text_size(px(type_scale::BODY)).rounded(px(radius::legacy::R4)).rounded(px(radius::legacy::R6)).rounded(px(radius::legacy::R8)).rounded(px(radius::LG)).border_l(px(border::THICK)).text_lg().w_2();\n}\n";
        assert_eq!(
            apply_plan(with_px, &plan_source(with_px, &table).expect("plan")),
            expected_with_px
        );

        let without_px = "use gpui::{Styled, div};\n\nfn f() {\n    div().p_2();\n}\nmod inner {\n    use gpui::{Styled, div};\n    fn g() {\n        div().rounded_md();\n    }\n}\n";
        let expected_without_px = "use gpui::{Styled, div};\n\nuse crate::theme::space;\n\nfn f() {\n    div().p(gpui::px(space::S2U));\n}\nmod inner {\n    use gpui::{Styled, div};\n    fn g() {\n        div().rounded(gpui::px(crate::theme::radius::legacy::R6));\n    }\n}\n";
        assert_eq!(
            apply_plan(without_px, &plan_source(without_px, &table).expect("plan")),
            expected_without_px
        );

        let super_glob = "use super::*;\n\nfn f() {\n    div().p_2();\n}\n";
        let expected_super_glob = "use super::*;\n\nuse crate::theme::space;\n\nfn f() {\n    div().p(gpui::px(space::S2U));\n}\n";
        assert_eq!(
            apply_plan(super_glob, &plan_source(super_glob, &table).expect("plan")),
            expected_super_glob
        );

        let nested_gpui_brace =
            "use gpui::{Styled, div, sub::{a, px, b}};\n\nfn f() {\n    div().p_2();\n}\n";
        let expected_nested = "use gpui::{Styled, div, sub::{a, px, b}};\n\nuse crate::theme::space;\n\nfn f() {\n    div().p(gpui::px(space::S2U));\n}\n";
        assert_eq!(
            apply_plan(
                nested_gpui_brace,
                &plan_source(nested_gpui_brace, &table).expect("plan")
            ),
            expected_nested
        );

        for shadowed_src in [
            "use gpui::{Styled, div, px};\nuse other::px;\n\nfn f() {\n    div().p_2();\n}\n",
            "pub(crate) use gpui::px;\nuse other::px;\n\nfn f() {\n    div().p_2();\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f(px: f32) {\n    let _ = px;\n    div().p_2();\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f() {\n    let px = 1.0;\n    let _ = px;\n    div().p_2();\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f() {\n    for px in [1.0] {\n        let _ = px;\n        div().p_2();\n    }\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f(v: Option<f32>) {\n    match v {\n        Some(px) => {\n            let _ = px;\n            div().p_2();\n        }\n        None => {}\n    }\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f() {\n    let _ = |el, px| {\n        let _ = (el, px);\n        div().p_2();\n    };\n}\n",
            "use gpui::{Styled, div, px};\n\nfn f(v: Option<f32>) {\n    if let Some(px) = v {\n        let _ = px;\n        div().p_2();\n    }\n}\n",
            "use gpui::{Styled, div, px};\n\nstruct S {\n    px: f32,\n}\n\nfn f(s: S) {\n    let S { px, .. } = s;\n    let _ = px;\n    div().p_2();\n}\n",
        ] {
            let out = apply_plan(
                shadowed_src,
                &plan_source(shadowed_src, &table).expect("plan"),
            );
            assert!(
                out.contains(".p(gpui::px(space::S2U))"),
                "shadowed px must fall back to gpui::px:\n{out}"
            );
        }

        let vis_gpui_px = "pub(crate) use gpui::px;\n\nfn f() {\n    div().p_2();\n}\n";
        let vis_out = apply_plan(
            vis_gpui_px,
            &plan_source(vis_gpui_px, &table).expect("plan"),
        );
        assert!(
            vis_out.contains(".p(px(space::S2U))"),
            "pub(crate) use gpui::px should not trigger false shadowing:\n{vis_out}"
        );
    }
}
