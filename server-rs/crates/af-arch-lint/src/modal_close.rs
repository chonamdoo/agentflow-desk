use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use syn::ext::IdentExt;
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

fn named(path: &syn::Path, name: &str) -> bool {
    path.get_ident().is_some_and(|id| id.unraw() == name)
}

fn cfg_value(meta: &Meta) -> Option<bool> {
    match meta {
        Meta::Path(path)
            if path
                .get_ident()
                .is_some_and(|ident| ident.unraw() == "test") =>
        {
            Some(false)
        }
        Meta::NameValue(pair)
            if named(&pair.path, "feature")
                && matches!(&pair.value, Expr::Lit(value) if matches!(&value.lit, Lit::Str(name) if name.value() == "test-support")) =>
        {
            Some(false)
        }
        Meta::List(list) if named(&list.path, "not") => {
            list.parse_args_with(single_condition).ok()?.0.map(|v| !v)
        }
        Meta::List(list) if named(&list.path, "all") || named(&list.path, "any") => {
            let all = named(&list.path, "all");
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
        .is_some_and(|end| end.ident.unraw() == "test")
    {
        return true;
    }
    let Meta::List(list) = meta else { return false };
    if named(&list.path, "cfg") {
        return list
            .parse_args_with(single_condition)
            .is_ok_and(|cond| cond.0 == Some(false));
    }
    conditional_attrs(meta)
        .is_some_and(|(guard, args)| guard.0 == Some(true) && args.iter().any(excludes_production))
}

fn conditional_attrs(meta: &Meta) -> Option<(Condition, Punctuated<Meta, Token![,]>)> {
    let Meta::List(list) = meta else { return None };
    if !named(&list.path, "cfg_attr") {
        return None;
    }
    list.parse_args_with(|input: ParseStream<'_>| {
        let guard: Condition = input.parse()?;
        input.parse::<Token![,]>()?;
        let args = Punctuated::<Meta, Token![,]>::parse_terminated(input)?;
        Ok((guard, args))
    })
    .ok()
}

fn declared_path(meta: &Meta) -> Option<Result<String, ()>> {
    if named(meta.path(), "path") {
        if let Meta::NameValue(pair) = meta
            && let Expr::Lit(expr) = &pair.value
            && let Lit::Str(value) = &expr.lit
        {
            return Some(Ok(value.value()));
        }
        return Some(Err(()));
    }
    let (guard, args) = conditional_attrs(meta)?;
    let inner = args.iter().find_map(declared_path)?;
    match guard.0 {
        Some(true) => Some(inner),
        Some(false) => None,
        None => Some(Err(())),
    }
}

fn module_path(attrs: &[Attribute]) -> Result<Option<String>, ()> {
    attrs
        .iter()
        .find_map(|attr| declared_path(&attr.meta))
        .transpose()
}

fn relative_path(path: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => clean.push(name),
            Component::CurDir => (),
            Component::ParentDir if clean.pop() => (),
            _ => return None,
        }
    }
    Some(clean)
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
    if func.qself.is_some() || func.path.leading_colon.is_some() {
        return false;
    }
    let mut segments = func.path.segments.iter().rev().map(|s| s.ident.unraw());
    if !segments
        .next()
        .is_some_and(|id| id == "render_modal_close_button")
    {
        return false;
    }
    if let Some(id) = segments.next()
        && id != "ui_components"
        && id != "crate"
        && id != "super"
        && id != "self"
    {
        return false;
    }
    segments.all(|id| id == "crate" || id == "super" || id == "self")
}

struct Module {
    implicit_base: PathBuf,
    explicit_base: PathBuf,
}

impl Module {
    fn child(&self, item: &syn::ItemMod) -> Option<(PathBuf, bool)> {
        Some(match module_path(&item.attrs).ok()? {
            Some(name) => (self.explicit_base.join(name), true),
            None => (
                self.implicit_base.join(item.ident.unraw().to_string()),
                false,
            ),
        })
    }
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct ModuleFile {
    path: PathBuf,
    directory: PathBuf,
    declared_in: Option<PathBuf>,
}

impl ModuleFile {
    fn lookup(&self) -> Option<Self> {
        Some(Self {
            path: relative_path(&self.path)?,
            directory: relative_path(&self.directory)?,
            declared_in: match &self.declared_in {
                Some(base) => Some(relative_path(base)?),
                None => None,
            },
        })
    }

    fn module(&self, file: &syn::File) -> Option<Module> {
        if let Some(base) = &self.declared_in
            && let Some(name) = module_path(&file.attrs).ok()?
        {
            let declared = Path::new("src").join(base).join(name);
            let parent = declared.parent()?.strip_prefix("src").ok()?;
            relative_path(parent)?;
            return Some(Module {
                implicit_base: parent.to_owned(),
                explicit_base: parent.to_owned(),
            });
        }
        Some(Module {
            implicit_base: self.directory.clone(),
            explicit_base: self.path.parent()?.to_owned(),
        })
    }
}

#[derive(Default)]
struct ModalIds {
    ids: BTreeSet<String>,
    excluded: bool,
    module: Option<Module>,
    pending: Vec<ModuleFile>,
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

    fn visit_block(&mut self, block: &'ast syn::Block) {
        if self.excluded {
            return;
        }
        let parent = self.module.as_mut().map(|module| {
            std::mem::replace(&mut module.implicit_base, module.explicit_base.clone())
        });
        visit::visit_block(self, block);
        if let (Some(module), Some(parent)) = (&mut self.module, parent) {
            module.implicit_base = parent;
        }
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if self.excluded
            || item
                .attrs
                .iter()
                .any(|attr| excludes_production(&attr.meta))
        {
            return;
        }
        let child = self.module.as_ref().and_then(|module| module.child(item));
        if let Some((_, items)) = &item.content {
            let scope = child.map(|(path, _)| Module {
                explicit_base: path.clone(),
                implicit_base: path,
            });
            let parent = std::mem::replace(&mut self.module, scope);
            for child in items {
                self.visit_item(child);
            }
            self.module = parent;
        } else if let Some((path, true)) = child {
            if let Some(base) = path.parent() {
                self.pending.push(ModuleFile {
                    directory: base.to_owned(),
                    path,
                    declared_in: None,
                });
            }
        } else if let Some((dir, false)) = child
            && let Some(module) = &self.module
        {
            for path in [dir.join("mod.rs"), dir.with_extension("rs")] {
                self.pending.push(ModuleFile {
                    path,
                    directory: dir.clone(),
                    declared_in: Some(module.explicit_base.clone()),
                });
            }
        }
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
                .is_some_and(|part| part.ident.unraw() == "vec")
        {
            return;
        }
        let group = proc_macro2::Group::new(proc_macro2::Delimiter::Bracket, mac.tokens.clone());
        if let Ok(expr) = syn::parse2::<Expr>(proc_macro2::TokenTree::Group(group).into()) {
            self.visit_expr(&expr);
        }
    }
}

fn entry_point(path: &Path) -> bool {
    let mut parts = path.iter();
    match parts.next().and_then(|name| name.to_str()) {
        Some("lib.rs" | "main.rs") => parts.next().is_none(),
        Some("bin") => match (parts.next(), parts.next(), parts.next()) {
            (Some(file), None, None) => Path::new(file).extension().is_some_and(|ext| ext == "rs"),
            (Some(_), Some(name), None) => name == "main.rs",
            _ => false,
        },
        _ => false,
    }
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
    if let Some(prefix) = input.keys().next().and_then(|path| {
        path.ancestors()
            .find(|dir| dir.ends_with("src") && input.keys().all(|path| path.starts_with(dir)))
    }) {
        let prefix = prefix.to_owned();
        input = input
            .into_iter()
            .map(|(path, source)| {
                (
                    path.strip_prefix(&prefix).unwrap_or(&path).to_owned(),
                    source,
                )
            })
            .collect();
    }
    let mut collector = ModalIds::default();
    let mut pending = Vec::new();
    let has_root = input.keys().any(|path| entry_point(path));
    for path in input.keys().filter(|path| !has_root || entry_point(path)) {
        if let Some(dir) = path.parent() {
            pending.push((
                ModuleFile {
                    path: path.clone(),
                    directory: dir.to_owned(),
                    declared_in: None,
                },
                Vec::<ModuleFile>::new(),
            ));
        }
    }
    let mut visited = BTreeSet::new();
    while let Some((entry, mut parents)) = pending.pop() {
        let Some(lookup) = entry.lookup() else {
            continue;
        };
        let Some(source) = input.get(&lookup.path) else {
            continue;
        };
        if parents.contains(&lookup) || !visited.insert(entry.clone()) {
            continue;
        }
        let file = match syn::parse_file(source) {
            Ok(file) => file,
            Err(error) => {
                eprintln!("gpui-modal-ids: {}: {error}", entry.path.display());
                return ExitCode::from(2);
            }
        };
        collector.module = entry.module(&file);
        collector.visit_file(&file);
        parents.push(lookup);
        pending.extend(
            collector
                .pending
                .drain(..)
                .map(|child| (child, parents.clone())),
        );
    }
    println!("{}", serde_json::json!(collector.ids));
    ExitCode::SUCCESS
}
