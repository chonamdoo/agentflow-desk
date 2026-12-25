use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::Span;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Expr, ExprBlock, ExprCall, ExprGroup, ExprParen, ExprReference, ExprStruct, ImplItem, Item,
    Member, Path as SynPath, Stmt, Token, TraitItem,
};

use crate::adapter::CheckPayload;
use crate::agy_terms::{Emitter, has_cfg_test};
use crate::glob::normalize_posix_path;
use crate::schema::CHECK_PROTOCOL_VERSION;

pub const ROUTING_BOUNDARY_RULE_ID: &str = "routing-boundary";
const AGY_PROVIDER_PATH: &str = "server-rs/crates/af-desk-server/src/providers/agy.rs";

fn line_of(span: Span) -> usize {
    span.start().line.max(1)
}

fn unwrap_expr(mut expr: &Expr) -> &Expr {
    while let Expr::Group(ExprGroup { expr: inner, .. })
    | Expr::Paren(ExprParen { expr: inner, .. })
    | Expr::Reference(ExprReference { expr: inner, .. }) = expr
    {
        expr = inner;
    }
    expr
}

fn path_segments(path: &SynPath) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

fn is_desk_mcp_tools_path(expr: &Expr) -> bool {
    let Expr::Path(path_expr) = unwrap_expr(expr) else {
        return false;
    };
    let segs = path_segments(&path_expr.path);
    segs.last().is_some_and(|last| last == "DeskMcpTools")
        && (segs.len() == 1 || segs.get(segs.len() - 2).is_some_and(|p| p == "BotRouting"))
}

fn collect_crate_rs_files(target_dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let mut files = Vec::new();
    let mut stack = vec![target_dir.join("server-rs/crates")];
    while let Some(dir) = stack.pop() {
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            let ft = entry.file_type().map_err(|e| format!("file type: {e}"))?;
            if ft.is_dir() {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if matches!(name, "target" | "tests" | "benches" | "examples") {
                    continue;
                }
                stack.push(path);
            } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some("rs") {
                let rel = path
                    .strip_prefix(target_dir)
                    .map_err(|e| format!("strip: {e}"))?;
                files.push((normalize_posix_path(&rel.to_string_lossy()), path));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

struct RoutingBoundaryVisitor<'a> {
    rel: &'a str,
    is_agy_provider: bool,
    saw_agy_capabilities: bool,
    em: &'a mut Emitter,
}

impl<'a> RoutingBoundaryVisitor<'a> {
    fn check_parser_call(
        &mut self,
        fn_name: &str,
        args: &Punctuated<Expr, Token![,]>,
        line: usize,
    ) {
        let routing_idx = match fn_name {
            "parse_room_response" => 1,
            "parse_subagent_plan" => 2,
            _ => return,
        };
        let Some(arg) = args.iter().nth(routing_idx) else {
            self.em.emit(
                self.rel,
                line,
                &format!(
                    "{fn_name} call outside #[cfg(test)] must pass a runtime-derived routing argument"
                ),
            );
            return;
        };
        match unwrap_expr(arg) {
            Expr::Path(p) => {
                let segs = path_segments(&p.path);
                if segs.last().is_some_and(|s| s == "ResponseTags") {
                    self.em.emit(
                        self.rel,
                        line_of(arg.span()),
                        &format!(
                            "{fn_name} call outside #[cfg(test)] must not pass hardcoded BotRouting::ResponseTags"
                        ),
                    );
                } else if segs.last().is_some_and(|s| s == "DeskMcpTools") {
                    self.em.emit(
                        self.rel,
                        line_of(arg.span()),
                        &format!(
                            "{fn_name} call outside #[cfg(test)] must pass a runtime-derived routing argument, not a hardcoded BotRouting variant"
                        ),
                    );
                }
            }
            Expr::Lit(_) => {
                self.em.emit(
                    self.rel,
                    line_of(arg.span()),
                    &format!(
                        "{fn_name} call outside #[cfg(test)] must pass a runtime-derived routing argument, not a literal"
                    ),
                );
            }
            _ => {}
        }
    }

    fn check_agy_capabilities(&mut self, st: &ExprStruct) {
        if !self.is_agy_provider {
            return;
        }
        let segs = path_segments(&st.path);
        if segs.last().is_none_or(|s| s != "Capabilities") {
            return;
        }
        self.saw_agy_capabilities = true;
        let routing_field = st
            .fields
            .iter()
            .find(|field| matches!(&field.member, Member::Named(ident) if ident == "bot_routing"));
        let Some(field) = routing_field else {
            self.em.emit(
                self.rel,
                line_of(st.span()),
                "agy Capabilities must declare bot_routing: BotRouting::DeskMcpTools",
            );
            return;
        };
        if !is_desk_mcp_tools_path(&field.expr) {
            self.em.emit(
                self.rel,
                line_of(field.span()),
                "agy provider descriptor must declare BotRouting::DeskMcpTools",
            );
        }
    }
}

impl<'ast> Visit<'ast> for RoutingBoundaryVisitor<'_> {
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Const(x) => &x.attrs,
            Item::Enum(x) => &x.attrs,
            Item::ExternCrate(x) => &x.attrs,
            Item::Fn(x) => &x.attrs,
            Item::ForeignMod(x) => &x.attrs,
            Item::Impl(x) => &x.attrs,
            Item::Macro(x) => &x.attrs,
            Item::Mod(x) => &x.attrs,
            Item::Static(x) => &x.attrs,
            Item::Struct(x) => &x.attrs,
            Item::Trait(x) => &x.attrs,
            Item::TraitAlias(x) => &x.attrs,
            Item::Type(x) => &x.attrs,
            Item::Union(x) => &x.attrs,
            Item::Use(x) => &x.attrs,
            _ => &[][..],
        };
        if has_cfg_test(attrs) {
            return;
        }
        visit::visit_item(self, item);
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        let attrs = match item {
            ImplItem::Const(x) => &x.attrs,
            ImplItem::Fn(x) => &x.attrs,
            ImplItem::Type(x) => &x.attrs,
            ImplItem::Macro(x) => &x.attrs,
            _ => &[][..],
        };
        if has_cfg_test(attrs) {
            return;
        }
        visit::visit_impl_item(self, item);
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        let attrs = match item {
            TraitItem::Const(x) => &x.attrs,
            TraitItem::Fn(x) => &x.attrs,
            TraitItem::Type(x) => &x.attrs,
            TraitItem::Macro(x) => &x.attrs,
            _ => &[][..],
        };
        if has_cfg_test(attrs) {
            return;
        }
        visit::visit_trait_item(self, item);
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let has_test = match stmt {
            Stmt::Local(l) => has_cfg_test(&l.attrs),
            Stmt::Item(i) => {
                self.visit_item(i);
                return;
            }
            Stmt::Expr(e, _) => match e {
                Expr::Block(b) => has_cfg_test(&b.attrs),
                _ => false,
            },
            Stmt::Macro(m) => has_cfg_test(&m.attrs),
        };
        if has_test {
            return;
        }
        visit::visit_stmt(self, stmt);
    }

    fn visit_expr_block(&mut self, block: &'ast ExprBlock) {
        if has_cfg_test(&block.attrs) {
            return;
        }
        visit::visit_expr_block(self, block);
    }

    fn visit_expr_struct(&mut self, st: &'ast ExprStruct) {
        self.check_agy_capabilities(st);
        visit::visit_expr_struct(self, st);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(path_expr) = unwrap_expr(&call.func)
            && let Some(fn_name) = path_expr.path.segments.last().map(|s| s.ident.to_string())
        {
            self.check_parser_call(&fn_name, &call.args, line_of(call.span()));
        }
        visit::visit_expr_call(self, call);
    }
}

pub fn run_routing_boundary_check(
    target_dir: &Path,
    rule_id: &str,
) -> Result<CheckPayload, String> {
    let mut em = Emitter::new(rule_id);
    for (rel, full) in collect_crate_rs_files(target_dir)? {
        let is_agy_provider = rel == AGY_PROVIDER_PATH;
        let raw = fs::read_to_string(&full).map_err(|e| format!("read {}: {e}", full.display()))?;
        if !is_agy_provider
            && !raw.contains("parse_room_response")
            && !raw.contains("parse_subagent_plan")
        {
            continue;
        }
        let ast = syn::parse_file(&raw).map_err(|e| format!("parse Rust file '{rel}': {e}"))?;
        let mut visitor = RoutingBoundaryVisitor {
            rel: &rel,
            is_agy_provider,
            saw_agy_capabilities: false,
            em: &mut em,
        };
        visitor.visit_file(&ast);
        if is_agy_provider && !visitor.saw_agy_capabilities {
            em.emit(
                &rel,
                1,
                "agy provider descriptor must declare Capabilities with BotRouting::DeskMcpTools",
            );
        }
    }
    Ok(CheckPayload {
        schema_version: CHECK_PROTOCOL_VERSION.into(),
        violations: em.into_violations(),
    })
}
