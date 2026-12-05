use super::lexer::{Kind, Token, attributes_before, is_cfg_attribute, parse_number, tokenize};

#[derive(Debug, Clone, PartialEq)]
pub struct TokenEntry {
    pub module: String,
    pub name: String,
    pub value: f32,
}

impl TokenEntry {
    pub fn path(&self) -> String {
        format!("{}::{}", self.module, self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TokenTable {
    entries: Vec<TokenEntry>,
}

impl TokenTable {
    pub fn parse(theme_src: &str) -> Result<Self, String> {
        let tokens = tokenize(theme_src);
        let mut modules: Vec<(String, usize)> = Vec::new();
        let mut depth = 0usize;
        let mut entries = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            let token = tokens[i];
            let item_depth = modules.last().map_or(0, |(_, body)| *body);
            if token.is_punct(theme_src, "{") {
                depth += 1;
            } else if token.is_punct(theme_src, "}") {
                if modules.last().is_some_and(|(_, body)| *body == depth) {
                    modules.pop();
                }
                depth = depth.saturating_sub(1);
            } else if token.is_ident(theme_src, "pub")
                && depth == item_depth
                && !is_conditional(theme_src, &tokens, i)
            {
                if let Some(name) = inline_module_name(theme_src, &tokens, i + 1) {
                    depth += 1;
                    modules.push((name.to_string(), depth));
                    i += 4;
                    continue;
                }
                if !modules.is_empty()
                    && let Some(entry) = f32_const(theme_src, &tokens, i + 1, &modules)
                {
                    entries.push(entry);
                }
            }
            i += 1;
        }
        if entries.is_empty() {
            return Err("no `pub const NAME: f32 = <literal>;` found inside theme modules".into());
        }
        Ok(Self { entries })
    }

    pub fn entries(&self) -> &[TokenEntry] {
        &self.entries
    }

    pub fn in_module<'a>(&'a self, module: &'a str) -> impl Iterator<Item = &'a TokenEntry> + 'a {
        self.entries.iter().filter(move |e| e.module == module)
    }

    pub fn value_of(&self, path: &str) -> Option<f32> {
        self.entries
            .iter()
            .find(|e| e.path() == path)
            .map(|e| e.value)
    }
}

fn is_conditional(src: &str, tokens: &[Token], item: usize) -> bool {
    attributes_before(src, tokens, item)
        .into_iter()
        .any(|body| is_cfg_attribute(src, &tokens[body]))
}

fn inline_module_name<'a>(src: &'a str, tokens: &[Token], i: usize) -> Option<&'a str> {
    let [kw, name, open] = tokens.get(i..i + 3)? else {
        return None;
    };
    (kw.is_ident(src, "mod") && name.kind == Kind::Ident && open.is_punct(src, "{"))
        .then(|| name.text(src))
}

fn f32_const(
    src: &str,
    tokens: &[Token],
    i: usize,
    modules: &[(String, usize)],
) -> Option<TokenEntry> {
    let [kw, name, colon, ty, eq, value, semi] = tokens.get(i..i + 7)? else {
        return None;
    };
    let shape = kw.is_ident(src, "const")
        && name.kind == Kind::Ident
        && colon.is_punct(src, ":")
        && ty.is_ident(src, "f32")
        && eq.is_punct(src, "=")
        && value.kind == Kind::Number
        && semi.is_punct(src, ";");
    if !shape {
        return None;
    }
    Some(TokenEntry {
        module: modules
            .iter()
            .map(|(m, _)| m.as_str())
            .collect::<Vec<_>>()
            .join("::"),
        name: name.text(src).to_string(),
        value: parse_number(value.text(src))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_literal_consts_in_nested_modules_only() {
        let src = "pub const TOP: f32 = 3.0;\npub mod space {\n    pub const S1U: f32 = 4.0;\n    pub mod legacy {\n        pub const PX3: f32 = 3.0;\n    }\n    pub const S2U: f32 = 8.0;\n}\npub mod sidebar {\n    pub const DERIVED: f32 = super::space::S2U * 2.0;\n    pub const NAME: &str = \"x\";\n}\npub mod radius {\n    pub const XS: f32 = 5.0;\n}\n";
        let table = TokenTable::parse(src).expect("table");
        let paths: Vec<(String, f32)> = table
            .entries()
            .iter()
            .map(|e| (e.path(), e.value))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("space::S1U".to_string(), 4.0),
                ("space::legacy::PX3".to_string(), 3.0),
                ("space::S2U".to_string(), 8.0),
                ("radius::XS".to_string(), 5.0),
            ]
        );
        assert_eq!(table.value_of("space::legacy::PX3"), Some(3.0));
    }

    #[test]
    fn ignores_private_nested_conditional_and_test_consts() {
        let src = "pub mod space {\n    pub const S2U: f32 = 8.0;\n    const PRIVATE: f32 = 9.0;\n    pub(crate) const CRATE: f32 = 10.0;\n    pub fn step() -> f32 {\n        pub const LOCAL: f32 = 11.0;\n        LOCAL\n    }\n    #[cfg(target_os = \"macos\")]\n    pub const MAC: f32 = 12.0;\n    mod hidden {\n        pub const HIDDEN: f32 = 13.0;\n    }\n    #[cfg(test)]\n    pub mod fixtures {\n        pub const FIXTURE: f32 = 14.0;\n    }\n}\n#[cfg(test)]\nmod tests {\n    pub mod space {\n        pub const TEST_ONLY: f32 = 15.0;\n    }\n}\n";
        let table = TokenTable::parse(src).expect("table");
        let paths: Vec<String> = table.entries().iter().map(TokenEntry::path).collect();
        assert_eq!(paths, vec!["space::S2U".to_string()]);
    }
}
