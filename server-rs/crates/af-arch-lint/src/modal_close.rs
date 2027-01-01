use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Lit, Meta, Token};

struct Condition(Option<bool>);

impl Parse for Condition {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(syn::LitBool) {
            return Ok(Self(Some(input.parse::<syn::LitBool>()?.value)));
        }
        Ok(Self(cfg_value(&input.parse()?)))
    }
}

fn single_condition(input: ParseStream<'_>) -> syn::Result<Condition> {
    let cond: Condition = input.parse()?;
    input.parse::<Option<Token![,]>>()?;
    Ok(cond)
}

fn cfg_value(meta: &Meta) -> Option<bool> {
    match meta {
        Meta::Path(path) if path.is_ident("test") => Some(false),
        Meta::NameValue(pair)
            if pair.path.is_ident("feature")
                && matches!(&pair.value, Expr::Lit(value) if matches!(&value.lit, Lit::Str(name) if name.value() == "test-support")) =>
        {
            Some(false)
        }
        Meta::List(list) if list.path.is_ident("not") => {
            list.parse_args_with(single_condition).ok()?.0.map(|v| !v)
        }
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let all = list.path.is_ident("all");
            let args = list
                .parse_args_with(Punctuated::<Condition, Token![,]>::parse_terminated)
                .ok()?;
            let mut result = Some(all);
            for arg in args {
                match arg.0 {
                    Some(value) if value != all => return Some(value),
                    None => result = None,
                    _ => {}
                }
            }
            result
        }
        _ => None,
    }
}

fn excludes_production(meta: &Meta) -> bool {
    if meta
        .path()
        .segments
        .last()
        .is_some_and(|end| end.ident == "test")
    {
        return true;
    }
    let Meta::List(list) = meta else { return false };
    if list.path.is_ident("cfg") {
        return list
            .parse_args_with(single_condition)
            .is_ok_and(|cond| cond.0 == Some(false));
    }
    list.path.is_ident("cfg_attr")
        && list
            .parse_args_with(|input: ParseStream<'_>| {
                let guard: Condition = input.parse()?;
                input.parse::<Token![,]>()?;
                let args = Punctuated::<Meta, Token![,]>::parse_terminated(input)?;
                Ok(guard.0 == Some(true) && args.iter().any(excludes_production))
            })
            .unwrap_or(false)
}

fn unparen(mut expr: &Expr) -> &Expr {
    while let Expr::Paren(paren) = expr {
        expr = &paren.expr;
    }
    expr
}

fn is_close_helper(expr: &Expr) -> bool {
    let Expr::Path(func) = unparen(expr) else {
        return false;
    };
    let mut segments = func.path.segments.iter().rev();
    if func.qself.is_some()
        || !segments
            .next()
            .is_some_and(|s| s.ident == "render_modal_close_button")
    {
        return false;
    }
    if let Some(parent) = segments.next()
        && parent.ident != "ui_components"
        && parent.ident != "super"
        && parent.ident != "self"
    {
        return false;
    }
    segments.all(|s| s.ident == "crate" || s.ident == "super" || s.ident == "self")
}

#[derive(Default)]
struct ModalIds {
    ids: BTreeSet<String>,
    excluded: bool,
}

macro_rules! scoped {
    ($($visit:ident : $node:ident),+ $(,)?) => {
        $(fn $visit(&mut self, node: &'ast syn::$node) {
            if !self.excluded {
                visit::$visit(self, node);
                self.excluded = false;
            }
        })+
    };
}

impl<'ast> Visit<'ast> for ModalIds {
    scoped! {
        visit_file: File, visit_item: Item, visit_impl_item: ImplItem,
        visit_trait_item: TraitItem, visit_foreign_item: ForeignItem,
        visit_stmt: Stmt, visit_expr: Expr, visit_arm: Arm,
        visit_variant: Variant, visit_field: Field, visit_field_value: FieldValue,
        visit_pat: Pat, visit_field_pat: FieldPat, visit_generic_param: GenericParam,
        visit_fn_arg: FnArg, visit_variadic: Variadic, visit_bare_fn_arg: BareFnArg,
        visit_bare_variadic: BareVariadic,
    }

    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        self.excluded |= excludes_production(&attr.meta);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if !is_close_helper(&call.func) {
            visit::visit_expr_call(self, call);
            return;
        }
        for attr in &call.attrs {
            self.visit_attribute(attr);
        }
        if self.excluded {
            return;
        }
        let mut first = true;
        for arg in &call.args {
            visit::visit_expr(self, arg);
            if std::mem::take(&mut self.excluded) {
                continue;
            }
            if first
                && let Expr::Lit(arg) = unparen(arg)
                && let Lit::Str(id) = &arg.lit
            {
                self.ids.insert(id.value());
            }
            first = false;
        }
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if self.excluded
            || !mac
                .path
                .segments
                .last()
                .is_some_and(|part| part.ident == "vec")
        {
            return;
        }
        let group = proc_macro2::Group::new(proc_macro2::Delimiter::Bracket, mac.tokens.clone());
        if let Ok(expr) = syn::parse2::<Expr>(proc_macro2::TokenTree::Group(group).into()) {
            self.visit_expr(&expr);
        }
    }
}

fn child_modules(
    items: &[syn::Item],
    dir: &Path,
    path_base: &Path,
    pending: &mut Vec<(PathBuf, PathBuf)>,
) {
    for item in items {
        let syn::Item::Mod(module) = item else {
            continue;
        };
        if module
            .attrs
            .iter()
            .any(|attr| excludes_production(&attr.meta))
        {
            continue;
        }
        let custom = module.attrs.iter().find_map(|attr| {
            let Meta::NameValue(pair) = &attr.meta else {
                return None;
            };
            let Expr::Lit(expr) = &pair.value else {
                return None;
            };
            let Lit::Str(value) = &expr.lit else {
                return None;
            };
            pair.path
                .is_ident("path")
                .then(|| path_base.join(value.value()))
        });
        let name = module.ident.to_string();
        let child = dir.join(name.trim_start_matches("r#"));
        if let Some((_, contents)) = &module.content {
            let child = custom.as_deref().unwrap_or(&child);
            child_modules(contents, child, child, pending);
        } else if let Some(path) = custom {
            pending.push((path.clone(), path.parent().unwrap_or(dir).to_owned()));
        } else {
            pending.push((child.join("mod.rs"), child.clone()));
            pending.push((child.with_extension("rs"), child));
        }
    }
}

fn entry_point(path: &Path) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let source = |dir: &Path| dir.as_os_str().is_empty() || dir.ends_with("src");
    let name = path.file_name().and_then(|name| name.to_str());
    if source(dir) {
        return matches!(name, Some("main.rs" | "lib.rs"));
    }
    let bin = |dir: &Path| dir.ends_with("bin") && dir.parent().is_some_and(source);
    bin(dir) || name == Some("main.rs") && dir.parent().is_some_and(bin)
}

pub fn run() -> ExitCode {
    let mut input: BTreeMap<PathBuf, String> =
        match serde_json::from_reader(std::io::stdin().lock()) {
            Ok(files) => files,
            Err(error) => {
                eprintln!("gpui-modal-ids: {error}");
                return ExitCode::from(2);
            }
        };
    let mut collector = ModalIds::default();
    let has_root = input.keys().any(|path| entry_point(path));
    let mut pending: Vec<_> = input
        .keys()
        .filter(|path| !has_root || entry_point(path))
        .map(|path| {
            (
                path.clone(),
                path.parent().unwrap_or(Path::new("")).to_owned(),
            )
        })
        .collect();
    while let Some((path, dir)) = pending.pop() {
        let Some(source) = input.remove(&path) else {
            continue;
        };
        let file = match syn::parse_file(&source) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("gpui-modal-ids: {}: {error}", path.display());
                return ExitCode::from(2);
            }
        };
        if file
            .attrs
            .iter()
            .any(|attr| excludes_production(&attr.meta))
        {
            continue;
        }
        child_modules(
            &file.items,
            &dir,
            path.parent().unwrap_or(&dir),
            &mut pending,
        );
        collector.visit_file(&file);
    }
    println!("{}", serde_json::json!(collector.ids));
    ExitCode::SUCCESS
}
