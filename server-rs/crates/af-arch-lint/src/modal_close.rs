use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, Lit, Meta, Token};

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
            cfg_value(&list.parse_args().ok()?).map(|v| !v)
        }
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let all = list.path.is_ident("all");
            let args = list
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .ok()?;
            let mut result = Some(all);
            for arg in args {
                match cfg_value(&arg) {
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
            .parse_args::<Meta>()
            .is_ok_and(|arg| cfg_value(&arg) == Some(false));
    }
    if list.path.is_ident("cfg_attr")
        && let Ok(args) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        && let Some(guard) = args.first()
        && cfg_value(guard) == Some(true)
    {
        return args.iter().skip(1).any(excludes_production);
    }
    false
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
        visit::visit_expr_call(self, call);
        if !self.excluded
            && let Expr::Path(func) = &*call.func
            && func.qself.is_none()
            && func
                .path
                .segments
                .last()
                .is_some_and(|end| end.ident == "render_modal_close_button")
            && let Some(Expr::Lit(arg)) = call.args.first()
            && !arg.attrs.iter().any(|attr| excludes_production(&attr.meta))
            && let Lit::Str(id) = &arg.lit
        {
            self.ids.insert(id.value());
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

pub fn run() -> ExitCode {
    let input: BTreeMap<String, String> = match serde_json::from_reader(std::io::stdin().lock()) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("gpui-modal-ids: {error}");
            return ExitCode::from(2);
        }
    };
    let mut collector = ModalIds::default();
    for (path, source) in input {
        match syn::parse_file(&source) {
            Ok(file) => collector.visit_file(&file),
            Err(error) => {
                eprintln!("gpui-modal-ids: {path}: {error}");
                return ExitCode::from(2);
            }
        }
    }
    println!("{}", serde_json::json!(collector.ids));
    ExitCode::SUCCESS
}
