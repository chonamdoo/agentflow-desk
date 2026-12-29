use std::collections::{BTreeMap, BTreeSet, HashMap};

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionExpression, AssignmentTarget,
    AssignmentTargetMaybeDefault, AssignmentTargetProperty, BinaryOperator, BindingPattern,
    CallExpression, ChainElement, Declaration, ExportDefaultDeclarationKind, Expression,
    FormalParameters, Function, FunctionBody, ImportDeclarationSpecifier, JSXAttributeItem,
    JSXAttributeName, JSXAttributeValue, JSXChild, JSXElement, JSXElementName, JSXExpression,
    JSXFragment, LogicalOperator, ModuleExportName, ObjectExpression, ObjectPropertyKind,
    Statement, TemplateLiteral, UnaryOperator, VariableDeclarationKind,
};
use oxc_parser::Parser;
use oxc_semantic::{Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};

use super::cap_guards::{
    Beh, CallTarget, CapRef, CapVal, Claim, FnKey, Site, Tracker, UnavailableUiBehavior, add_sites,
    disabled_claims,
};
use super::web_extract::{WebFileCalls, extract_web_calls_with_offsets};
use super::{ClientHttpCall, is_skipped_web_path};
use crate::lexer::LexedFile;

type ParsedWebFile = WebFileCalls;

#[derive(Default)]
struct ExportGraph {
    default_exports: BTreeMap<String, String>,
    reexports: BTreeMap<FnKey, FnKey>,
    star_reexports: BTreeMap<String, Vec<String>>,
    defined: BTreeSet<FnKey>,
    recall_checks: BTreeSet<FnKey>,
    http_groups: BTreeMap<String, BTreeSet<String>>,
    http_client_methods: BTreeSet<String>,
}

impl ExportGraph {
    fn resolve(&self, file: &str, sym: &str) -> FnKey {
        let mut cur = (file.to_string(), sym.to_string());
        for _ in 0..8 {
            if cur.1 == "default"
                && let Some(actual) = self.default_exports.get(&cur.0)
                && actual != "default"
            {
                cur.1 = actual.clone();
                continue;
            }
            if let Some(next) = self.reexports.get(&cur) {
                cur = next.clone();
                continue;
            }
            if !self.defined.contains(&cur)
                && let Some(found) = self.resolve_star(&cur.0, &cur.1, 0)
            {
                return found;
            }
            break;
        }
        cur
    }

    fn resolve_star(&self, file: &str, sym: &str, depth: usize) -> Option<FnKey> {
        if depth >= 8 {
            return None;
        }
        for target in self.star_reexports.get(file)? {
            let key = (target.clone(), sym.to_string());
            if self.defined.contains(&key) {
                return Some(key);
            }
            if let Some(next) = self.reexports.get(&key) {
                return Some(self.resolve(&next.0, &next.1));
            }
            if let Some(found) = self.resolve_star(target, sym, depth + 1) {
                return Some(found);
            }
        }
        None
    }
}

pub(super) fn is_web_source(rel: &str) -> bool {
    (rel.ends_with(".ts") || rel.ends_with(".tsx") || rel.ends_with(".js") || rel.ends_with(".jsx"))
        && !is_skipped_web_path(rel)
}

pub(super) fn analyze_web_sources(
    files: &BTreeMap<String, String>,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let entries: Vec<(&str, &str)> = files
        .iter()
        .filter(|(rel, _)| is_web_source(rel))
        .map(|(rel, src)| (rel.as_str(), src.as_str()))
        .collect();
    let extracted = super::map_parallel_bounded(&entries, &|(rel, src)| {
        let pf = extract_web_calls_with_offsets(src, rel)?;
        Ok::<_, String>(((*rel).to_string(), pf))
    })?;
    let parsed: BTreeMap<String, ParsedWebFile> = extracted.into_iter().collect();
    analyze_extracted_web_sources(files, parsed, web_fns)
}

pub(super) fn analyze_extracted_web_sources(
    files: &BTreeMap<String, String>,
    mut parsed: BTreeMap<String, WebFileCalls>,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let all_paths: BTreeSet<String> = parsed.keys().cloned().collect();
    let mut exports = ExportGraph::default();

    for rel in &all_paths {
        collect_file_exports(&files[rel], rel, &all_paths, &mut exports)?;
    }

    let clients: Vec<String> = parsed
        .keys()
        .filter(|rel| rel.ends_with("/api/http-client.ts"))
        .cloned()
        .collect();
    for rel in clients {
        client_methods(files, &mut parsed, rel, &all_paths, &exports, web_fns)?;
    }
    for (file, name) in web_fns.keys() {
        if file == "<http-client>"
            && let Some((group, method)) = name.split_once('.')
        {
            if group == "$client" {
                exports.http_client_methods.insert(method.into());
            } else {
                exports
                    .http_groups
                    .entry(group.into())
                    .or_default()
                    .insert(method.into());
            }
        }
    }
    let pending: Vec<(String, WebFileCalls)> = parsed.into_iter().collect();
    let per_file = super::map_parallel_bounded(&pending, &|(rel, pf)| {
        let mut local_fns = BTreeMap::new();
        analyze_web_file(pf, &files[rel], rel, &all_paths, &exports, &mut local_fns)?;
        Ok::<_, String>(local_fns)
    })?;
    for local_fns in per_file {
        for (key, sites) in local_fns {
            web_fns.entry(key).or_default().extend(sites);
        }
    }
    Ok(())
}

fn client_name(name: &str) -> bool {
    matches!(name, "client" | "api") || name.ends_with("Client")
}

fn is_client_factory_name(name: &str) -> bool {
    matches!(
        name,
        "createHttpClient" | "createClient" | "useClient" | "useOptionalClient"
    )
}

fn is_client_module_source(source: &str) -> bool {
    matches!(
        source,
        "./api" | "./http-client" | "@/lib/api" | "@/lib/api/http-client"
    ) || source.ends_with("/api")
        || source.ends_with("/api/http-client")
}

fn unwrap_expr<'b, 'a>(mut expr: &'b Expression<'a>) -> &'b Expression<'a> {
    loop {
        match expr {
            Expression::ParenthesizedExpression(p) => expr = &p.expression,
            Expression::TSAsExpression(a) => expr = &a.expression,
            Expression::TSNonNullExpression(n) => expr = &n.expression,
            Expression::TSSatisfiesExpression(s) => expr = &s.expression,
            Expression::TSTypeAssertion(t) => expr = &t.expression,
            Expression::TSInstantiationExpression(i) => expr = &i.expression,
            _ => return expr,
        }
    }
}

fn unwrap_expr_with_chain<'b, 'a>(mut expr: &'b Expression<'a>) -> (&'b Expression<'a>, bool) {
    let mut in_chain = false;
    loop {
        match expr {
            Expression::ParenthesizedExpression(p) => expr = &p.expression,
            Expression::TSAsExpression(a) => expr = &a.expression,
            Expression::TSNonNullExpression(n) => expr = &n.expression,
            Expression::TSSatisfiesExpression(s) => expr = &s.expression,
            Expression::TSTypeAssertion(t) => expr = &t.expression,
            Expression::TSInstantiationExpression(i) => expr = &i.expression,
            Expression::ChainExpression(c) => {
                in_chain = true;
                match &c.expression {
                    ChainElement::CallExpression(_) => return (expr, true),
                    ChainElement::TSNonNullExpression(n) => expr = &n.expression,
                    ChainElement::StaticMemberExpression(_)
                    | ChainElement::ComputedMemberExpression(_)
                    | ChainElement::PrivateFieldExpression(_) => return (expr, true),
                }
            }
            _ => return (expr, in_chain),
        }
    }
}

fn static_expr_key(expr: &Expression<'_>) -> Option<String> {
    match unwrap_expr(expr) {
        Expression::StringLiteral(s) => Some(s.value.to_string()),
        Expression::TemplateLiteral(t) => static_template_str(t),
        _ => None,
    }
}

fn static_template_str(t: &TemplateLiteral<'_>) -> Option<String> {
    if !t.expressions.is_empty() || t.quasis.len() != 1 {
        return None;
    }
    t.quasis[0].value.cooked.map(|s| s.to_string())
}

fn is_num_expr(expr: &Expression<'_>) -> bool {
    matches!(unwrap_expr(expr), Expression::NumericLiteral(_))
}

fn bool_expr(expr: &Expression<'_>) -> Option<bool> {
    match unwrap_expr(expr) {
        Expression::BooleanLiteral(b) => Some(b.value),
        _ => None,
    }
}

enum FnLike<'b, 'a> {
    Function(&'b Function<'a>),
    Arrow(&'b ArrowFunctionExpression<'a>),
}

impl<'b, 'a> FnLike<'b, 'a> {
    fn params(&self) -> &'b FormalParameters<'a> {
        match self {
            Self::Function(f) => &f.params,
            Self::Arrow(a) => &a.params,
        }
    }
    fn body(&self) -> Option<&'b FunctionBody<'a>> {
        match self {
            Self::Function(f) => f.body.as_deref(),
            Self::Arrow(a) => Some(&a.body),
        }
    }
}

fn is_hoc_wrapper(callee: &Expression<'_>) -> bool {
    match unwrap_expr(callee) {
        Expression::Identifier(id) => {
            matches!(id.name.as_str(), "memo" | "forwardRef" | "useCallback")
        }
        Expression::StaticMemberExpression(m) => {
            matches!(unwrap_expr(&m.object), Expression::Identifier(id) if id.name == "React")
                && matches!(
                    m.property.name.as_str(),
                    "memo" | "forwardRef" | "useCallback"
                )
        }
        _ => false,
    }
}

fn unwrap_hoc_fn<'b, 'a>(mut expr: &'b Expression<'a>) -> Option<FnLike<'b, 'a>> {
    loop {
        match unwrap_expr(expr) {
            Expression::ArrowFunctionExpression(a) => return Some(FnLike::Arrow(a)),
            Expression::FunctionExpression(f) => return Some(FnLike::Function(f)),
            Expression::CallExpression(call) if is_hoc_wrapper(&call.callee) => {
                let first = call.arguments.first()?.as_expression()?;
                expr = first;
            }
            _ => return None,
        }
    }
}

struct TopFn<'b, 'a> {
    name: String,
    span: Span,
    fn_like: FnLike<'b, 'a>,
    is_default: bool,
}

fn extract_top_fns<'b, 'a>(stmts: &'b [Statement<'a>]) -> Vec<TopFn<'b, 'a>> {
    let mut out = Vec::new();
    for stmt in stmts {
        match stmt {
            Statement::FunctionDeclaration(f) => {
                if let Some(id) = &f.id {
                    out.push(TopFn {
                        name: id.name.to_string(),
                        span: f.span,
                        fn_like: FnLike::Function(f),
                        is_default: false,
                    });
                }
            }
            Statement::VariableDeclaration(v) => {
                for decl in &v.declarations {
                    if let (BindingPattern::BindingIdentifier(id), Some(init)) =
                        (&decl.id, &decl.init)
                        && let Some(fn_like) = unwrap_hoc_fn(init)
                    {
                        out.push(TopFn {
                            name: id.name.to_string(),
                            span: init.span(),
                            fn_like,
                            is_default: false,
                        });
                    }
                }
            }
            Statement::ExportNamedDeclaration(e) => {
                let Some(decl) = &e.declaration else {
                    continue;
                };
                match decl {
                    Declaration::FunctionDeclaration(f) => {
                        if let Some(id) = &f.id {
                            out.push(TopFn {
                                name: id.name.to_string(),
                                span: f.span,
                                fn_like: FnLike::Function(f),
                                is_default: false,
                            });
                        }
                    }
                    Declaration::VariableDeclaration(v) => {
                        for d in &v.declarations {
                            if let (BindingPattern::BindingIdentifier(id), Some(init)) =
                                (&d.id, &d.init)
                                && let Some(fn_like) = unwrap_hoc_fn(init)
                            {
                                out.push(TopFn {
                                    name: id.name.to_string(),
                                    span: init.span(),
                                    fn_like,
                                    is_default: false,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            Statement::ExportDefaultDeclaration(e) => match &e.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                    let name =
                        f.id.as_ref()
                            .map_or_else(|| "default".into(), |id| id.name.to_string());
                    out.push(TopFn {
                        name,
                        span: f.span,
                        fn_like: FnLike::Function(f),
                        is_default: true,
                    });
                }
                decl => {
                    if let Some(expr) = decl.as_expression()
                        && let Some(fn_like) = unwrap_hoc_fn(expr)
                    {
                        out.push(TopFn {
                            name: "default".into(),
                            span: expr.span(),
                            fn_like,
                            is_default: true,
                        });
                    }
                }
            },
            _ => {}
        }
    }
    out
}

fn export_name(name: &ModuleExportName<'_>) -> String {
    match name {
        ModuleExportName::IdentifierName(id) => id.name.to_string(),
        ModuleExportName::IdentifierReference(id) => id.name.to_string(),
        ModuleExportName::StringLiteral(s) => s.value.to_string(),
    }
}

fn collect_file_exports(
    src: &str,
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &mut ExportGraph,
) -> Result<(), String> {
    let allocator = Allocator::default();
    let ty = SourceType::from_path(rel_path).map_err(|e| format!("{rel_path}: {e}"))?;
    let parsed = Parser::new(&allocator, src, ty).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("{rel_path}: {error}"));
    }
    for tf in extract_top_fns(&parsed.program.body) {
        if rel_path.ends_with("/lib/recall.ts") && checks_recall_gate_ast(&tf.name, &tf.fn_like) {
            exports
                .recall_checks
                .insert((rel_path.into(), tf.name.clone()));
        }
        exports.defined.insert((rel_path.into(), tf.name.clone()));
        if tf.is_default {
            exports.default_exports.insert(rel_path.into(), tf.name);
        }
    }
    for stmt in &parsed.program.body {
        match stmt {
            Statement::ExportDefaultDeclaration(e) => {
                if let Some(Expression::Identifier(id)) =
                    e.declaration.as_expression().map(unwrap_expr)
                {
                    exports
                        .default_exports
                        .insert(rel_path.into(), id.name.to_string());
                }
            }
            Statement::ExportAllDeclaration(e) => {
                if e.export_kind.is_type() {
                    continue;
                }
                if let Some(target) =
                    resolve_ts_import(rel_path, e.source.value.as_str(), all_paths)
                {
                    exports
                        .star_reexports
                        .entry(rel_path.into())
                        .or_default()
                        .push(target);
                }
            }
            Statement::ExportNamedDeclaration(e) => {
                if e.export_kind.is_type() {
                    continue;
                }
                let Some(source) = &e.source else {
                    continue;
                };
                let Some(target) = resolve_ts_import(rel_path, source.value.as_str(), all_paths)
                else {
                    continue;
                };
                for spec in &e.specifiers {
                    if spec.export_kind.is_type() {
                        continue;
                    }
                    let orig = export_name(&spec.local);
                    let exported = export_name(&spec.exported);
                    exports
                        .reexports
                        .insert((rel_path.into(), exported), (target.clone(), orig));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn checks_recall_gate_ast(name: &str, fn_like: &FnLike<'_, '_>) -> bool {
    let expected: &[&str] = match name {
        "recallGate" => &["capabilities", "id", "connection"],
        "useRecallGate" => &["id"],
        _ => return false,
    };
    let params = fn_like.params();
    if params.rest.is_some() || params.items.len() != expected.len() {
        return false;
    }
    for (p, &want) in params.items.iter().zip(expected) {
        if !matches!(&p.pattern, BindingPattern::BindingIdentifier(b) if b.name == want) {
            return false;
        }
    }
    let Some(body) = fn_like.body() else {
        return false;
    };
    match name {
        "recallGate" => check_recall_gate_body(&body.statements),
        "useRecallGate" => check_use_recall_gate_body(&body.statements),
        _ => false,
    }
}

fn is_fail_gate_return(stmt: &Statement<'_>) -> bool {
    let Statement::ReturnStatement(ret) = stmt else {
        return false;
    };
    let Some(Expression::ObjectExpression(obj)) = ret.argument.as_ref().map(unwrap_expr) else {
        return false;
    };
    if obj.properties.len() != 2 {
        return false;
    }
    let (
        Some(ObjectPropertyKind::ObjectProperty(p0)),
        Some(ObjectPropertyKind::ObjectProperty(p1)),
    ) = (obj.properties.first(), obj.properties.get(1))
    else {
        return false;
    };
    let ok_false = p0.key.static_name().as_deref() == Some("ok")
        && matches!(unwrap_expr(&p0.value), Expression::BooleanLiteral(b) if !b.value);
    let reason_ok = p1.key.static_name().as_deref() == Some("reason")
        && (matches!(unwrap_expr(&p1.value), Expression::StringLiteral(_))
            || matches!(
                unwrap_expr(&p1.value),
                Expression::StaticMemberExpression(m)
                    if matches!(unwrap_expr(&m.object), Expression::Identifier(id) if id.name == "state")
                        && m.property.name == "reason"
            ));
    ok_false && reason_ok
}

fn is_ident_named(expr: &Expression<'_>, name: &str) -> bool {
    matches!(unwrap_expr(expr), Expression::Identifier(id) if id.name == name)
}

fn check_recall_gate_body(stmts: &[Statement<'_>]) -> bool {
    let mut start = None;
    for (idx, stmt) in stmts.iter().enumerate() {
        if let Statement::VariableDeclaration(v) = stmt
            && v.kind == VariableDeclarationKind::Const
            && v.declarations.len() == 1
            && let d = &v.declarations[0]
            && matches!(&d.id, BindingPattern::BindingIdentifier(b) if b.name == "state")
            && let Some(Expression::CallExpression(call)) = d.init.as_ref().map(unwrap_expr)
            && is_ident_named(&call.callee, "capabilityState")
            && call.arguments.len() == 2
            && call.arguments[0]
                .as_expression()
                .is_some_and(|e| is_ident_named(e, "capabilities"))
            && call.arguments[1]
                .as_expression()
                .is_some_and(|e| is_ident_named(e, "id"))
        {
            start = Some(idx);
            break;
        }
        if !is_fail_gate_return(stmt) {
            if let Statement::IfStatement(ifs) = stmt
                && ifs.alternate.is_none()
                && !stmt_mentions_recall_idents(&ifs.test)
                && is_fail_gate_stmt(&ifs.consequent)
            {
                continue;
            }
            return false;
        }
    }
    let Some(idx) = start else {
        return false;
    };
    let Some(Statement::IfStatement(ifs)) = stmts.get(idx + 1) else {
        return false;
    };
    let cond_ok = matches!(
        unwrap_expr(&ifs.test),
        Expression::BinaryExpression(b)
            if b.operator == BinaryOperator::StrictEquality
                && matches!(unwrap_expr(&b.left), Expression::StaticMemberExpression(m)
                    if is_ident_named(&m.object, "state") && m.property.name == "state")
                && matches!(unwrap_expr(&b.right), Expression::StringLiteral(s) if s.value == "available")
    );
    if !cond_ok || ifs.alternate.is_some() {
        return false;
    }
    let ret_ok = match &ifs.consequent {
        Statement::ReturnStatement(_) => is_ok_gate_return(&ifs.consequent),
        Statement::BlockStatement(b) => b.body.len() == 1 && is_ok_gate_return(&b.body[0]),
        _ => false,
    };
    if !ret_ok {
        return false;
    }
    stmts[idx + 2..].iter().all(is_fail_gate_return)
}

fn is_fail_gate_stmt(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ReturnStatement(_) => is_fail_gate_return(stmt),
        Statement::BlockStatement(b) => b.body.len() == 1 && is_fail_gate_return(&b.body[0]),
        _ => false,
    }
}

fn is_ok_gate_return(stmt: &Statement<'_>) -> bool {
    let Statement::ReturnStatement(ret) = stmt else {
        return false;
    };
    let Some(Expression::ObjectExpression(obj)) = ret.argument.as_ref().map(unwrap_expr) else {
        return false;
    };
    if obj.properties.len() != 2 {
        return false;
    }
    let (
        Some(ObjectPropertyKind::ObjectProperty(p0)),
        Some(ObjectPropertyKind::ObjectProperty(p1)),
    ) = (obj.properties.first(), obj.properties.get(1))
    else {
        return false;
    };
    p0.key.static_name().as_deref() == Some("ok")
        && matches!(unwrap_expr(&p0.value), Expression::BooleanLiteral(b) if b.value)
        && p1.key.static_name().as_deref() == Some("capability")
        && is_ident_named(&p1.value, "id")
}

fn stmt_mentions_recall_idents(expr: &Expression<'_>) -> bool {
    match unwrap_expr(expr) {
        Expression::Identifier(id) => {
            matches!(id.name.as_str(), "id" | "capabilityState" | "recallGate")
        }
        Expression::StaticMemberExpression(m) => stmt_mentions_recall_idents(&m.object),
        Expression::ComputedMemberExpression(m) => {
            stmt_mentions_recall_idents(&m.object) || stmt_mentions_recall_idents(&m.expression)
        }
        Expression::UnaryExpression(u) => stmt_mentions_recall_idents(&u.argument),
        Expression::BinaryExpression(b) => {
            stmt_mentions_recall_idents(&b.left) || stmt_mentions_recall_idents(&b.right)
        }
        Expression::LogicalExpression(l) => {
            stmt_mentions_recall_idents(&l.left) || stmt_mentions_recall_idents(&l.right)
        }
        Expression::CallExpression(c) => {
            stmt_mentions_recall_idents(&c.callee)
                || c.arguments
                    .iter()
                    .any(|a| a.as_expression().is_some_and(stmt_mentions_recall_idents))
        }
        _ => false,
    }
}

fn check_use_recall_gate_body(stmts: &[Statement<'_>]) -> bool {
    let mut start = None;
    for (idx, stmt) in stmts.iter().enumerate() {
        if let Statement::VariableDeclaration(v) = stmt
            && v.kind == VariableDeclarationKind::Const
            && v.declarations.len() == 1
            && let d = &v.declarations[0]
            && matches!(&d.id, BindingPattern::BindingIdentifier(b) if b.name == "gate")
            && let Some(Expression::CallExpression(call)) = d.init.as_ref().map(unwrap_expr)
            && is_ident_named(&call.callee, "recallGate")
            && call.arguments.len() == 3
            && call.arguments[0].as_expression().is_some_and(|e| {
                matches!(
                    unwrap_expr(e),
                    Expression::StaticMemberExpression(m)
                        if is_ident_named(&m.object, "snapshot") && m.property.name == "capabilities"
                )
            })
            && call.arguments[1]
                .as_expression()
                .is_some_and(|e| is_ident_named(e, "id"))
            && call.arguments[2]
                .as_expression()
                .is_some_and(|e| is_ident_named(e, "connection"))
        {
            start = Some(idx);
            break;
        }
        if let Statement::VariableDeclaration(v) = stmt {
            for d in &v.declarations {
                if matches!(&d.id, BindingPattern::BindingIdentifier(b) if matches!(b.name.as_str(), "id" | "capabilityState" | "recallGate"))
                {
                    return false;
                }
                if d.init.as_ref().is_some_and(stmt_mentions_recall_idents) {
                    return false;
                }
            }
            continue;
        }
        return false;
    }
    let Some(idx) = start else {
        return false;
    };
    let mut saw_return = false;
    for stmt in &stmts[idx + 1..] {
        match stmt {
            Statement::IfStatement(ifs)
                if ifs.alternate.is_none() && is_fail_gate_stmt(&ifs.consequent) => {}
            Statement::ReturnStatement(ret)
                if !saw_return
                    && ret
                        .argument
                        .as_ref()
                        .is_some_and(|e| is_ident_named(e, "gate")) =>
            {
                saw_return = true;
            }
            _ => return false,
        }
    }
    saw_return
}

fn client_methods(
    files: &BTreeMap<String, String>,
    parsed: &mut BTreeMap<String, ParsedWebFile>,
    client_file: String,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let mut pending: Vec<(String, String, Option<String>)> =
        vec![(client_file, "createHttpClient".into(), None)];
    while let Some((file, factory, group)) = pending.pop() {
        if !seen.insert((file.clone(), factory.clone(), group.clone())) {
            continue;
        }
        let Some(src) = files.get(&file) else {
            continue;
        };
        let Some(pf) = parsed.get_mut(&file) else {
            continue;
        };
        let allocator = Allocator::default();
        let ty = SourceType::from_path(&file).map_err(|e| format!("{file}: {e}"))?;
        let ast = Parser::new(&allocator, src, ty).parse();
        if let Some(error) = ast.errors.first() {
            return Err(format!("{file}: {error}"));
        }
        let imports = collect_imports_by_name(&ast.program.body, &file, all_paths, exports);
        for tf in extract_top_fns(&ast.program.body) {
            if tf.name != factory {
                continue;
            }
            let Some(body) = tf.fn_like.body() else {
                continue;
            };
            let mut const_objects: BTreeMap<String, Option<&ObjectExpression<'_>>> =
                BTreeMap::new();
            for stmt in &body.statements {
                if let Statement::VariableDeclaration(v) = stmt {
                    for d in &v.declarations {
                        if let BindingPattern::BindingIdentifier(id) = &d.id {
                            let obj = (v.kind == VariableDeclarationKind::Const)
                                .then(|| d.init.as_ref().map(unwrap_expr))
                                .flatten()
                                .and_then(|e| match e {
                                    Expression::ObjectExpression(o) => Some(o.as_ref()),
                                    _ => None,
                                });
                            const_objects
                                .entry(id.name.to_string())
                                .and_modify(|slot| *slot = None)
                                .or_insert(obj);
                        }
                    }
                    continue;
                }
                let Statement::ReturnStatement(ret) = stmt else {
                    continue;
                };
                let Some(arg) = ret.argument.as_ref().map(unwrap_expr) else {
                    continue;
                };
                let obj = match arg {
                    Expression::ObjectExpression(o) => Some(o.as_ref()),
                    Expression::Identifier(id) => {
                        const_objects.get(id.name.as_str()).copied().flatten()
                    }
                    _ => None,
                };
                let Some(obj) = obj else {
                    continue;
                };
                for prop in &obj.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = prop else {
                        continue;
                    };
                    let Some(name) = p.key.static_name() else {
                        continue;
                    };
                    let val = unwrap_expr(&p.value);
                    if matches!(
                        val,
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
                    ) {
                        let target_group = group.as_deref().unwrap_or("$client");
                        take_method_calls(
                            &mut pf.calls,
                            p.span,
                            name.as_ref(),
                            target_group,
                            web_fns,
                        );
                    } else if let Expression::ObjectExpression(sub) = val {
                        for sp in &sub.properties {
                            let ObjectPropertyKind::ObjectProperty(mp) = sp else {
                                continue;
                            };
                            let Some(method_name) = mp.key.static_name() else {
                                continue;
                            };
                            let mv = unwrap_expr(&mp.value);
                            if matches!(
                                mv,
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                            ) {
                                take_method_calls(
                                    &mut pf.calls,
                                    mp.span,
                                    method_name.as_ref(),
                                    name.as_ref(),
                                    web_fns,
                                );
                            }
                        }
                    } else if let Expression::CallExpression(call) = val
                        && let Expression::Identifier(callee) = unwrap_expr(&call.callee)
                    {
                        let (next_file, next_factory) = imports
                            .get(callee.name.as_str())
                            .cloned()
                            .unwrap_or_else(|| (file.clone(), callee.name.to_string()));
                        pending.push((next_file, next_factory, Some(name.to_string())));
                    }
                }
            }
        }
    }
    Ok(())
}

fn take_method_calls(
    calls: &mut Vec<(ClientHttpCall, usize)>,
    span: Span,
    method: &str,
    group: &str,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) {
    let start = span.start as usize;
    let end = span.end as usize;
    calls.retain(|(c, off)| {
        if *off < start || *off >= end {
            return true;
        }
        add_sites(
            web_fns,
            "<http-client>",
            format!("{group}.{method}"),
            vec![(
                c.line,
                CallTarget::Http(c.method.clone(), c.path.clone()),
                vec![],
            )],
        );
        false
    });
}

fn collect_imports_by_name(
    stmts: &[Statement<'_>],
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
) -> BTreeMap<String, FnKey> {
    let mut map = BTreeMap::new();
    for stmt in stmts {
        let Statement::ImportDeclaration(import) = stmt else {
            continue;
        };
        if import.import_kind.is_type() {
            continue;
        }
        let spec = import.source.value.as_str();
        let Some(res) = resolve_ts_import(rel_path, spec, all_paths)
            .or_else(|| (spec == "@tanstack/react-query").then(|| spec.to_string()))
        else {
            continue;
        };
        let Some(specifiers) = &import.specifiers else {
            continue;
        };
        for s in specifiers {
            match s {
                ImportDeclarationSpecifier::ImportSpecifier(sp) if !sp.import_kind.is_type() => {
                    let orig = export_name(&sp.imported);
                    let resolved = exports.resolve(&res, &orig);
                    map.insert(sp.local.name.to_string(), resolved);
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(sp) => {
                    let resolved = exports.resolve(&res, "default");
                    map.insert(sp.local.name.to_string(), resolved);
                }
                _ => {}
            }
        }
    }
    map
}

struct FileImports {
    imports: HashMap<SymbolId, FnKey>,
    raw_imports: HashMap<SymbolId, (String, String)>,
    ns_imports: HashMap<SymbolId, String>,
    raw_ns_imports: HashMap<SymbolId, String>,
}

fn collect_imports_by_symbol(
    stmts: &[Statement<'_>],
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
) -> FileImports {
    let mut imports = HashMap::new();
    let mut raw_imports = HashMap::new();
    let mut ns_imports = HashMap::new();
    let mut raw_ns_imports = HashMap::new();
    for stmt in stmts {
        let Statement::ImportDeclaration(import) = stmt else {
            continue;
        };
        if import.import_kind.is_type() {
            continue;
        }
        let spec = import.source.value.as_str();
        let resolved_file = resolve_ts_import(rel_path, spec, all_paths)
            .or_else(|| (spec == "@tanstack/react-query").then(|| spec.to_string()));
        let Some(specifiers) = &import.specifiers else {
            continue;
        };
        for s in specifiers {
            match s {
                ImportDeclarationSpecifier::ImportSpecifier(sp) if !sp.import_kind.is_type() => {
                    if let Some(sym) = sp.local.symbol_id.get() {
                        let orig = export_name(&sp.imported);
                        raw_imports.insert(sym, (spec.to_string(), orig.clone()));
                        if let Some(res) = &resolved_file {
                            imports.insert(sym, exports.resolve(res, &orig));
                        }
                    }
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(sp) => {
                    if let Some(sym) = sp.local.symbol_id.get() {
                        raw_imports.insert(sym, (spec.to_string(), "default".to_string()));
                        if let Some(res) = &resolved_file {
                            imports.insert(sym, exports.resolve(res, "default"));
                        }
                    }
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(sp) => {
                    if let Some(sym) = sp.local.symbol_id.get() {
                        raw_ns_imports.insert(sym, spec.to_string());
                        if let Some(res) = &resolved_file {
                            ns_imports.insert(sym, res.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    FileImports {
        imports,
        raw_imports,
        ns_imports,
        raw_ns_imports,
    }
}

fn resolve_ts_import(from_file: &str, spec: &str, all_paths: &BTreeSet<String>) -> Option<String> {
    let base = if let Some(rest) = spec.strip_prefix("@/") {
        let src_prefix = from_file
            .find("/src/")
            .map_or("app/apps/web/src", |idx| &from_file[..idx + 4]);
        format!("{src_prefix}/{rest}")
    } else if spec.starts_with('.') {
        let mut parts: Vec<&str> = from_file
            .rsplit_once('/')
            .map_or(vec![], |(d, _)| d.split('/').collect());
        for seg in spec.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                s => parts.push(s),
            }
        }
        parts.join("/")
    } else {
        return None;
    };
    let stem = base
        .strip_suffix(".js")
        .or_else(|| base.strip_suffix(".jsx"))
        .unwrap_or(&base);
    [
        "",
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        "/index.ts",
        "/index.tsx",
        "/index.js",
        "/index.jsx",
    ]
    .into_iter()
    .flat_map(|ext| [format!("{base}{ext}"), format!("{stem}{ext}")])
    .find(|c| all_paths.contains(c))
}

fn analyze_web_file(
    pf: &ParsedWebFile,
    src: &str,
    rel_path: &str,
    all_paths: &BTreeSet<String>,
    exports: &ExportGraph,
    web_fns: &mut BTreeMap<FnKey, Vec<Site>>,
) -> Result<(), String> {
    let is_jsx_file = rel_path.ends_with(".tsx") || rel_path.ends_with(".jsx");
    let allocator = Allocator::default();
    let ty = SourceType::from_path(rel_path).map_err(|e| format!("{rel_path}: {e}"))?;
    let parsed = Parser::new(&allocator, src, ty).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("{rel_path}: {error}"));
    }
    let semantic = SemanticBuilder::new().build(&parsed.program).semantic;
    let file_imports =
        collect_imports_by_symbol(&parsed.program.body, rel_path, all_paths, exports);
    let imports = file_imports.imports;
    let raw_imports = file_imports.raw_imports;
    let ns_imports = file_imports.ns_imports;
    let raw_ns_imports = file_imports.raw_ns_imports;
    let top_fns = extract_top_fns(&parsed.program.body);
    let fn_spans: Vec<(u32, u32)> = top_fns
        .iter()
        .map(|tf| (tf.span.start, tf.span.end))
        .collect();
    let unresolved = super::web_client_bindings::module_client_sites_with_semantic(
        &semantic,
        &fn_spans,
        &exports.http_groups,
        &exports.http_client_methods,
        &pf.lex,
    );
    if !unresolved.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), unresolved);
    }
    let mut http_keys: Vec<(usize, usize)> =
        pf.calls.iter().map(|(c, off)| (*off, c.line)).collect();
    http_keys.sort();
    http_keys.dedup();
    let keyed_calls = pf
        .calls
        .iter()
        .cloned()
        .map(|(c, off)| {
            let line = c.line;
            (c, (line, off))
        })
        .collect();
    let mut tr = Tracker::new(keyed_calls, false);
    for tf in top_fns {
        let Some(body) = tf.fn_like.body() else {
            continue;
        };
        let is_component = is_jsx_file && body_has_jsx(body);
        tr.sites.clear();
        tr.active.clear();
        tr.in_handler = false;
        let mut ctx = WebCtx {
            tr: &mut tr,
            fns: web_fns,
            file: rel_path.into(),
            owner: tf.name.clone(),
            lex: &pf.lex,
            semantic: &semantic,
            imports: &imports,
            raw_imports: &raw_imports,
            ns_imports: &ns_imports,
            raw_ns_imports: &raw_ns_imports,
            exports,
            http_keys: &http_keys,
            env: HashMap::new(),
            local_handlers: HashMap::new(),
            is_component,
            in_query: false,
        };
        ctx.scan_formal_params(tf.fn_like.params());
        ctx.scan_fn_body(body);
        let sites = std::mem::take(&mut ctx.tr.sites);
        add_sites(ctx.fns, rel_path, tf.name, sites);
    }
    let mod_sites = tr.finish();
    if !mod_sites.is_empty() {
        add_sites(web_fns, rel_path, "<module>".into(), mod_sites);
    }
    Ok(())
}

fn body_has_jsx(body: &FunctionBody<'_>) -> bool {
    body.statements.iter().any(stmt_has_jsx)
}

fn stmt_has_jsx(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ReturnStatement(r) => r.argument.as_ref().is_some_and(expr_has_jsx),
        Statement::ExpressionStatement(e) => expr_has_jsx(&e.expression),
        Statement::BlockStatement(b) => b.body.iter().any(stmt_has_jsx),
        Statement::IfStatement(s) => {
            expr_has_jsx(&s.test)
                || stmt_has_jsx(&s.consequent)
                || s.alternate.as_ref().is_some_and(stmt_has_jsx)
        }
        Statement::VariableDeclaration(v) => v
            .declarations
            .iter()
            .any(|d| d.init.as_ref().is_some_and(expr_has_jsx)),
        Statement::SwitchStatement(s) => s
            .cases
            .iter()
            .any(|c| c.consequent.iter().any(stmt_has_jsx)),
        Statement::TryStatement(t) => {
            t.block.body.iter().any(stmt_has_jsx)
                || t.handler
                    .as_ref()
                    .is_some_and(|h| h.body.body.iter().any(stmt_has_jsx))
                || t.finalizer
                    .as_ref()
                    .is_some_and(|f| f.body.iter().any(stmt_has_jsx))
        }
        Statement::ForStatement(f) => stmt_has_jsx(&f.body),
        Statement::ForInStatement(f) => stmt_has_jsx(&f.body),
        Statement::ForOfStatement(f) => stmt_has_jsx(&f.body),
        Statement::WhileStatement(w) => stmt_has_jsx(&w.body),
        Statement::DoWhileStatement(d) => stmt_has_jsx(&d.body),
        Statement::LabeledStatement(l) => stmt_has_jsx(&l.body),
        Statement::FunctionDeclaration(f) => f.body.as_deref().is_some_and(body_has_jsx),
        _ => false,
    }
}

fn expr_has_jsx(expr: &Expression<'_>) -> bool {
    match unwrap_expr(expr) {
        Expression::JSXElement(_) | Expression::JSXFragment(_) => true,
        Expression::ConditionalExpression(c) => {
            expr_has_jsx(&c.test) || expr_has_jsx(&c.consequent) || expr_has_jsx(&c.alternate)
        }
        Expression::LogicalExpression(l) => expr_has_jsx(&l.left) || expr_has_jsx(&l.right),
        Expression::SequenceExpression(s) => s.expressions.iter().any(expr_has_jsx),
        Expression::ArrowFunctionExpression(a) => body_has_jsx(&a.body),
        Expression::FunctionExpression(f) => f.body.as_deref().is_some_and(body_has_jsx),
        Expression::CallExpression(c) => {
            expr_has_jsx(&c.callee)
                || c.arguments
                    .iter()
                    .any(|a| a.as_expression().is_some_and(expr_has_jsx))
        }
        Expression::ArrayExpression(a) => a
            .elements
            .iter()
            .any(|el| el.as_expression().is_some_and(expr_has_jsx)),
        Expression::ObjectExpression(o) => o.properties.iter().any(|p| match p {
            ObjectPropertyKind::ObjectProperty(prop) => expr_has_jsx(&prop.value),
            ObjectPropertyKind::SpreadProperty(sp) => expr_has_jsx(&sp.argument),
        }),
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct ExprMode<'b> {
    is_call_callee: bool,
    is_direct_event_handler: bool,
    parent_member_key: Option<&'b str>,
}

enum MemberKey<'b, 'a> {
    Static(&'b str),
    Dynamic(&'b Expression<'a>),
}

#[derive(Debug, Clone)]
enum WebVal {
    Val(CapVal),
    NullableState(CapRef),
    Gate(CapRef),
    ClientGroup(String),
    Client,
}

impl WebVal {
    fn into_cap(self) -> Option<CapVal> {
        match self {
            Self::Val(v) => Some(v),
            Self::NullableState(_) | Self::Gate(_) | Self::ClientGroup(_) | Self::Client => None,
        }
    }
}

struct WebCtx<'a, 's> {
    tr: &'a mut Tracker,
    fns: &'a mut BTreeMap<FnKey, Vec<Site>>,
    file: String,
    owner: String,
    lex: &'a LexedFile,
    semantic: &'s Semantic<'a>,
    imports: &'a HashMap<SymbolId, FnKey>,
    raw_imports: &'a HashMap<SymbolId, (String, String)>,
    ns_imports: &'a HashMap<SymbolId, String>,
    raw_ns_imports: &'a HashMap<SymbolId, String>,
    exports: &'a ExportGraph,
    http_keys: &'a [(usize, usize)],
    env: HashMap<SymbolId, Option<WebVal>>,
    local_handlers: HashMap<SymbolId, String>,
    is_component: bool,
    in_query: bool,
}

impl<'a, 's> WebCtx<'a, 's> {
    fn hide(&self) -> Beh {
        (!self.tr.in_handler && self.is_component).then_some(UnavailableUiBehavior::Hidden)
    }

    fn line_of(&self, offset: u32) -> usize {
        self.lex.line_of_offset(offset as usize)
    }

    fn take_http_in_span(&mut self, span: Span) {
        let start = span.start as usize;
        let end = span.end as usize;
        let lo = self.http_keys.partition_point(|&(off, _)| off < start);
        for &(off, line) in &self.http_keys[lo..] {
            if off >= end {
                break;
            }
            self.tr.take_http((line, off));
        }
    }

    fn ref_symbol(&self, id: &oxc_ast::ast::IdentifierReference<'_>) -> Option<SymbolId> {
        id.reference_id
            .get()
            .and_then(|r| self.semantic.scoping().get_reference(r).symbol_id())
    }

    fn emit_web_ident(&mut self, id: &oxc_ast::ast::IdentifierReference<'_>) {
        let line = self.line_of(id.span.start);
        let sym = self.ref_symbol(id);
        let (file, name) = if let Some(s) = sym
            && let Some(local) = self.local_handlers.get(&s)
        {
            (self.file.clone(), local.clone())
        } else if let Some(s) = sym
            && let Some(imported) = self.imports.get(&s)
        {
            imported.clone()
        } else if !is_ignored_web(&id.name) {
            (self.file.clone(), id.name.to_string())
        } else {
            return;
        };
        self.tr.emit(line, CallTarget::Fn(file, name, false));
    }

    fn emit_ns_web(&mut self, line: usize, ns_sym: SymbolId, member: &str) {
        if let Some(target_file) = self.ns_imports.get(&ns_sym) {
            let (res_file, res_sym) = self.exports.resolve(target_file, member);
            self.tr.emit(line, CallTarget::Fn(res_file, res_sym, false));
        }
    }

    fn emit_detached(&mut self, line: usize, offset: u32, target: CallTarget) {
        add_sites(
            self.fns,
            &self.file,
            format!("<detached@{offset}>"),
            vec![(line, target, vec![])],
        );
    }

    fn emit_detached_all_client_methods(&mut self, line: usize, offset: u32) {
        let sites = self
            .exports
            .http_client_methods
            .iter()
            .filter(|m| !is_ignored_web(m))
            .map(|m| {
                (
                    line,
                    CallTarget::Fn("<http-client>".into(), format!("$client.{m}"), false),
                    vec![],
                )
            })
            .collect();
        add_sites(self.fns, &self.file, format!("<detached@{offset}>"), sites);
    }

    fn emit_detached_group_methods(&mut self, line: usize, offset: u32, group: &str) {
        let Some(methods) = self.exports.http_groups.get(group) else {
            return;
        };
        let sites = methods
            .iter()
            .map(|m| {
                (
                    line,
                    CallTarget::Fn("<http-client>".into(), format!("{group}.{m}"), false),
                    vec![],
                )
            })
            .collect();
        add_sites(self.fns, &self.file, format!("<detached@{offset}>"), sites);
    }

    fn emit_detached_all_groups(&mut self, line: usize, offset: u32, method_filter: Option<&str>) {
        let mut sites = Vec::new();
        for (group, methods) in &self.exports.http_groups {
            for method in methods {
                if method_filter.is_none_or(|f| f == method) {
                    sites.push((
                        line,
                        CallTarget::Fn("<http-client>".into(), format!("{group}.{method}"), false),
                        vec![],
                    ));
                }
            }
        }
        if !sites.is_empty() {
            add_sites(self.fns, &self.file, format!("<detached@{offset}>"), sites);
        }
    }

    fn is_query_import_ident(
        &self,
        id: &oxc_ast::ast::IdentifierReference<'_>,
        name: &str,
    ) -> bool {
        self.ref_symbol(id).is_some_and(|sym| {
            self.raw_imports
                .get(&sym)
                .is_some_and(|(src, imported)| src == "@tanstack/react-query" && imported == name)
        })
    }

    fn is_skip_token_expr(&self, expr: &Expression<'_>) -> bool {
        matches!(unwrap_expr(expr), Expression::Identifier(id) if self.is_query_import_ident(id, "skipToken"))
    }

    fn is_client_factory_call(&self, call: &CallExpression<'_>) -> bool {
        let callee = unwrap_expr(&call.callee);
        match callee {
            Expression::Identifier(id) => {
                if let Some(sym) = self.ref_symbol(id) {
                    if let Some((src, imported)) = self.raw_imports.get(&sym) {
                        return is_client_factory_name(imported)
                            && (is_client_module_source(src) || is_client_factory_name(imported));
                    }
                    if self.env.contains_key(&sym) {
                        return false;
                    }
                }
                is_client_factory_name(&id.name)
            }
            Expression::StaticMemberExpression(m) => {
                if let Expression::Identifier(ns) = unwrap_expr(&m.object)
                    && let Some(sym) = self.ref_symbol(ns)
                    && let Some(src) = self.raw_ns_imports.get(&sym)
                {
                    return is_client_module_source(src)
                        && is_client_factory_name(m.property.name.as_str());
                }
                false
            }
            Expression::ComputedMemberExpression(m) => {
                if let Some(key) = m.static_property_name()
                    && let Expression::Identifier(ns) = unwrap_expr(&m.object)
                    && let Some(sym) = self.ref_symbol(ns)
                    && let Some(src) = self.raw_ns_imports.get(&sym)
                {
                    return is_client_module_source(src) && is_client_factory_name(key.as_ref());
                }
                false
            }
            _ => false,
        }
    }

    fn eval_cap(&self, expr: &Expression<'_>) -> Option<CapVal> {
        self.eval_web(expr).and_then(WebVal::into_cap)
    }

    fn eval_web(&self, expr: &Expression<'_>) -> Option<WebVal> {
        let (e, in_chain) = unwrap_expr_with_chain(expr);
        match e {
            Expression::LogicalExpression(l) => match l.operator {
                LogicalOperator::Or => {
                    CapVal::comb(true, self.eval_cap(&l.left), self.eval_cap(&l.right))
                        .map(WebVal::Val)
                }
                LogicalOperator::And => {
                    CapVal::comb(false, self.eval_cap(&l.left), self.eval_cap(&l.right))
                        .map(WebVal::Val)
                }
                LogicalOperator::Coalesce => None,
            },
            Expression::BinaryExpression(b) => {
                let eq = match b.operator {
                    BinaryOperator::StrictEquality | BinaryOperator::Equality => true,
                    BinaryOperator::StrictInequality | BinaryOperator::Inequality => false,
                    _ => return None,
                };
                if let Some(val) = self.eval_state_eq(&b.left, &b.right, eq) {
                    return Some(WebVal::Val(val));
                }
                if let Some(val) = self.eval_bool_eq(&b.left, &b.right, eq) {
                    return Some(WebVal::Val(val));
                }
                None
            }
            Expression::UnaryExpression(u) if u.operator == UnaryOperator::LogicalNot => {
                CapVal::not(self.eval_cap(&u.argument)).map(WebVal::Val)
            }
            Expression::CallExpression(call) => {
                if self.is_client_factory_call(call) {
                    return Some(WebVal::Client);
                }
                if let Expression::Identifier(id) = unwrap_expr(&call.callee) {
                    if id.name == "Boolean"
                        && self.ref_symbol(id).is_none()
                        && call.arguments.len() == 1
                    {
                        return call.arguments[0]
                            .as_expression()
                            .and_then(|arg| self.eval_cap(arg))
                            .map(WebVal::Val);
                    }
                    if id.name == "useRecallGate"
                        && call.arguments.len() == 1
                        && let Some(arg) = call.arguments[0].as_expression()
                        && let Some(cap_id) = static_expr_key(arg)
                        && self.is_verified_recall_gate(id)
                    {
                        return Some(WebVal::Gate(CapRef::Wire(cap_id)));
                    }
                    if let Some(val) = self.match_cap_call(id, call) {
                        return Some(if in_chain {
                            match val {
                                WebVal::Val(CapVal::State(c)) => WebVal::NullableState(c),
                                other => other,
                            }
                        } else {
                            val
                        });
                    }
                }
                None
            }
            Expression::StaticMemberExpression(m) => {
                self.eval_member(&m.object, m.property.name.as_str(), false)
            }
            Expression::ComputedMemberExpression(m) => {
                if let Some(key) = m.static_property_name() {
                    self.eval_member(&m.object, key.as_ref(), false)
                } else {
                    None
                }
            }
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) => {
                    self.eval_member(&m.object, m.property.name.as_str(), true)
                }
                ChainElement::ComputedMemberExpression(m) => {
                    let key = m.static_property_name()?;
                    self.eval_member(&m.object, key.as_ref(), true)
                }
                ChainElement::CallExpression(call) => {
                    if self.is_client_factory_call(call) {
                        return Some(WebVal::Client);
                    }
                    if let Expression::Identifier(id) = unwrap_expr(&call.callee)
                        && let Some(val) = self.match_cap_call(id, call)
                    {
                        return Some(match val {
                            WebVal::Val(CapVal::State(c)) => WebVal::NullableState(c),
                            other => other,
                        });
                    }
                    None
                }
                ChainElement::TSNonNullExpression(n) => self.eval_web(&n.expression),
                ChainElement::PrivateFieldExpression(_) => None,
            },
            Expression::Identifier(id) => {
                if let Some(sym) = self.ref_symbol(id)
                    && let Some(bound) = self.env.get(&sym)
                {
                    return bound.clone();
                }
                if client_name(&id.name) {
                    return Some(WebVal::Client);
                }
                None
            }
            _ => None,
        }
    }

    fn eval_member(&self, object: &Expression<'_>, prop: &str, opt: bool) -> Option<WebVal> {
        if prop == "ok"
            && let Some(WebVal::Gate(cap)) = self.eval_web(object)
        {
            return Some(WebVal::Val(CapVal::single(cap, true)));
        }
        if self.is_caps_items_member(object) {
            return Some(WebVal::NullableState(CapRef::Wire(prop.to_string())));
        }
        let _ = opt;
        if client_name(prop) {
            return Some(WebVal::Client);
        }
        if self.exports.http_groups.contains_key(prop) {
            let recv = self.eval_web(object);
            if matches!(recv, Some(WebVal::Client | WebVal::ClientGroup(_))) {
                return Some(WebVal::ClientGroup(prop.to_string()));
            }
        }
        None
    }

    fn is_caps_items_member(&self, expr: &Expression<'_>) -> bool {
        let (e, _) = unwrap_expr_with_chain(expr);
        let prop_ok =
            |obj: &Expression<'_>, name: &str| name == "items" && self.expr_mentions_caps(obj);
        match e {
            Expression::StaticMemberExpression(m) => prop_ok(&m.object, m.property.name.as_str()),
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) => {
                    prop_ok(&m.object, m.property.name.as_str())
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn expr_mentions_caps(&self, expr: &Expression<'_>) -> bool {
        let (e, _) = unwrap_expr_with_chain(expr);
        match e {
            Expression::Identifier(id) => matches!(id.name.as_str(), "capabilities" | "caps"),
            Expression::StaticMemberExpression(m) => {
                matches!(m.property.name.as_str(), "capabilities" | "caps")
            }
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) => {
                    matches!(m.property.name.as_str(), "capabilities" | "caps")
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn is_verified_recall_gate(&self, id: &oxc_ast::ast::IdentifierReference<'_>) -> bool {
        let sym = self.ref_symbol(id);
        if let Some(s) = sym
            && self.env.contains_key(&s)
        {
            return false;
        }
        let target_file = if let Some(s) = sym
            && let Some((file, imported)) = self.imports.get(&s)
        {
            if imported != "useRecallGate" {
                return false;
            }
            file.clone()
        } else {
            self.file.clone()
        };
        ["useRecallGate", "recallGate"].iter().all(|name| {
            self.exports
                .recall_checks
                .contains(&(target_file.clone(), (*name).into()))
        })
    }

    fn match_cap_call(
        &self,
        id: &oxc_ast::ast::IdentifierReference<'_>,
        call: &CallExpression<'_>,
    ) -> Option<WebVal> {
        let cap_id = match call.arguments.len() {
            1 => call.arguments[0]
                .as_expression()
                .and_then(static_expr_key)?,
            n if n >= 2 => call.arguments[1]
                .as_expression()
                .and_then(static_expr_key)?,
            _ => return None,
        };
        match id.name.as_str() {
            "capabilityState" => Some(WebVal::Val(CapVal::State(CapRef::Wire(cap_id)))),
            "isCapabilityAvailable" | "hasCapability" => {
                Some(WebVal::Val(CapVal::single(CapRef::Wire(cap_id), true)))
            }
            _ => None,
        }
    }

    fn eval_state_eq(
        &self,
        lhs: &Expression<'_>,
        rhs: &Expression<'_>,
        eq: bool,
    ) -> Option<CapVal> {
        let (target, lit) = if let Some(s) = static_expr_key(lhs) {
            (rhs, s)
        } else {
            (lhs, static_expr_key(rhs)?)
        };
        if !matches!(lit.as_str(), "available" | "unavailable") {
            return None;
        }
        let (t, outer_chain) = unwrap_expr_with_chain(target);
        let (recv_expr, is_opt) = match t {
            Expression::StaticMemberExpression(m) if m.property.name == "state" => {
                (&m.object, outer_chain)
            }
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) if m.property.name == "state" => {
                    (&m.object, true)
                }
                _ => return None,
            },
            _ => return None,
        };
        let recv = self.eval_web(recv_expr)?;
        let (cap, nullable) = match recv {
            WebVal::Val(CapVal::State(cap)) => (cap, is_opt),
            WebVal::NullableState(cap) => (cap, true),
            _ => return None,
        };
        if nullable && lit == "unavailable" {
            return None;
        }
        Some(CapVal::single(cap, (lit == "available") == eq))
    }

    fn eval_bool_eq(&self, lhs: &Expression<'_>, rhs: &Expression<'_>, eq: bool) -> Option<CapVal> {
        let (expr, b) = if let Some(b) = bool_expr(lhs) {
            (rhs, b)
        } else {
            (lhs, bool_expr(rhs)?)
        };
        let v = self.eval_cap(expr)?;
        if matches!(v, CapVal::State(_)) {
            return None;
        }
        if b == eq {
            Some(v)
        } else {
            CapVal::not(Some(v))
        }
    }

    fn scan_formal_params(&mut self, params: &FormalParameters<'a>) {
        for p in &params.items {
            self.scan_binding_pattern(&p.pattern, false, false);
        }
        if let Some(rest) = &params.rest {
            self.scan_binding_pattern(&rest.rest.argument, false, false);
        }
    }

    fn scan_binding_pattern(
        &mut self,
        pattern: &BindingPattern<'a>,
        dynamic_is_client: bool,
        in_client_context: bool,
    ) {
        match pattern {
            BindingPattern::BindingIdentifier(b) => {
                if let Some(sym) = b.symbol_id.get() {
                    if in_client_context && client_name(&b.name) {
                        self.env.insert(sym, Some(WebVal::Client));
                    } else {
                        self.env.entry(sym).or_insert(None);
                    }
                }
            }
            BindingPattern::AssignmentPattern(a) => {
                self.scan_expr(&a.right, false, false, None);
                self.scan_binding_pattern(&a.left, dynamic_is_client, in_client_context);
            }
            BindingPattern::ArrayPattern(arr) => {
                for el in arr.elements.iter().flatten() {
                    self.scan_binding_pattern(el, dynamic_is_client, in_client_context);
                }
                if let Some(rest) = &arr.rest {
                    self.scan_binding_pattern(&rest.argument, dynamic_is_client, in_client_context);
                }
            }
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    let key_opt = prop.key.static_name().map(|k| k.to_string());
                    let line = self.line_of(prop.span.start);
                    let mut nested_client = in_client_context;
                    let mut nested_dyn = dynamic_is_client;
                    match key_opt.as_deref() {
                        Some(key) => {
                            if client_name(key) {
                                nested_client = true;
                                nested_dyn = true;
                                if let BindingPattern::BindingIdentifier(b) = &prop.value
                                    && let Some(sym) = b.symbol_id.get()
                                {
                                    self.env.insert(sym, Some(WebVal::Client));
                                }
                            } else {
                                if self.exports.http_client_methods.contains(key)
                                    && !is_ignored_web(key)
                                {
                                    self.emit_detached(
                                        line,
                                        prop.span.start,
                                        CallTarget::Fn(
                                            "<http-client>".into(),
                                            format!("$client.{key}"),
                                            false,
                                        ),
                                    );
                                }
                                if in_client_context && self.exports.http_groups.contains_key(key) {
                                    self.emit_detached_group_methods(line, prop.span.start, key);
                                    if let BindingPattern::BindingIdentifier(b) = &prop.value
                                        && let Some(sym) = b.symbol_id.get()
                                    {
                                        self.env.insert(
                                            sym,
                                            Some(WebVal::ClientGroup(key.to_string())),
                                        );
                                    }
                                }
                            }
                        }
                        None => {
                            if prop.computed {
                                self.scan_expr(prop.key.to_expression(), false, false, None);
                            }
                            if dynamic_is_client {
                                self.emit_detached_all_client_methods(line, prop.span.start);
                                self.emit_detached_all_groups(line, prop.span.start, None);
                            }
                        }
                    }
                    self.scan_binding_pattern(&prop.value, nested_dyn, nested_client);
                }
                if let Some(rest) = &obj.rest {
                    if in_client_context {
                        let line = self.line_of(rest.span.start);
                        self.emit_detached_all_client_methods(line, rest.span.start);
                        self.emit_detached_all_groups(line, rest.span.start, None);
                    }
                    self.scan_binding_pattern(&rest.argument, false, false);
                }
            }
        }
    }

    fn scan_assignment_target(
        &mut self,
        target: &AssignmentTarget<'a>,
        dynamic_is_client: bool,
        in_client_context: bool,
    ) {
        match target {
            AssignmentTarget::ObjectAssignmentTarget(obj) => {
                for prop in &obj.properties {
                    match prop {
                        AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => {
                            let key = p.binding.name.as_str();
                            let line = self.line_of(p.span.start);
                            if let Some(init) = &p.init {
                                self.scan_expr(init, false, false, None);
                            }
                            if self.exports.http_client_methods.contains(key)
                                && !is_ignored_web(key)
                            {
                                self.emit_detached(
                                    line,
                                    p.span.start,
                                    CallTarget::Fn(
                                        "<http-client>".into(),
                                        format!("$client.{key}"),
                                        false,
                                    ),
                                );
                            }
                            if in_client_context && self.exports.http_groups.contains_key(key) {
                                self.emit_detached_group_methods(line, p.span.start, key);
                            }
                            if let Some(sym) = self.ref_symbol(&p.binding) {
                                if in_client_context && self.exports.http_groups.contains_key(key) {
                                    self.env
                                        .insert(sym, Some(WebVal::ClientGroup(key.to_string())));
                                } else {
                                    self.env.insert(sym, None);
                                }
                            }
                        }
                        AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                            let key_opt = p.name.static_name().map(|k| k.to_string());
                            let line = self.line_of(p.span.start);
                            let mut nested_client = in_client_context;
                            let mut nested_dyn = dynamic_is_client;
                            match key_opt.as_deref() {
                                Some(key) => {
                                    if client_name(key) {
                                        nested_client = true;
                                        nested_dyn = true;
                                    } else {
                                        if self.exports.http_client_methods.contains(key)
                                            && !is_ignored_web(key)
                                        {
                                            self.emit_detached(
                                                line,
                                                p.span.start,
                                                CallTarget::Fn(
                                                    "<http-client>".into(),
                                                    format!("$client.{key}"),
                                                    false,
                                                ),
                                            );
                                        }
                                        if in_client_context
                                            && self.exports.http_groups.contains_key(key)
                                        {
                                            self.emit_detached_group_methods(
                                                line,
                                                p.span.start,
                                                key,
                                            );
                                        }
                                    }
                                }
                                None => {
                                    if p.computed {
                                        self.scan_expr(p.name.to_expression(), false, false, None);
                                    }
                                    if dynamic_is_client {
                                        self.emit_detached_all_client_methods(line, p.span.start);
                                        self.emit_detached_all_groups(line, p.span.start, None);
                                    }
                                }
                            }
                            self.scan_assignment_target_maybe_default(
                                &p.binding,
                                nested_dyn,
                                nested_client,
                            );
                        }
                    }
                }
                if let Some(rest) = &obj.rest {
                    if in_client_context {
                        let line = self.line_of(rest.span.start);
                        self.emit_detached_all_client_methods(line, rest.span.start);
                        self.emit_detached_all_groups(line, rest.span.start, None);
                    }
                    self.scan_assignment_target(&rest.target, false, false);
                }
            }
            AssignmentTarget::ArrayAssignmentTarget(arr) => {
                for el in arr.elements.iter().flatten() {
                    self.scan_assignment_target_maybe_default(
                        el,
                        dynamic_is_client,
                        in_client_context,
                    );
                }
                if let Some(rest) = &arr.rest {
                    self.scan_assignment_target(&rest.target, dynamic_is_client, in_client_context);
                }
            }
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                if let Some(sym) = self.ref_symbol(id) {
                    self.env.insert(sym, None);
                }
            }
            _ => {}
        }
    }

    fn scan_assignment_target_maybe_default(
        &mut self,
        target: &AssignmentTargetMaybeDefault<'a>,
        dynamic_is_client: bool,
        in_client_context: bool,
    ) {
        match target {
            AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(w) => {
                self.scan_expr(&w.init, false, false, None);
                self.scan_assignment_target(&w.binding, dynamic_is_client, in_client_context);
            }
            other => {
                if let Some(t) = other.as_assignment_target() {
                    self.scan_assignment_target(t, dynamic_is_client, in_client_context);
                }
            }
        }
    }

    fn scan_fn_body(&mut self, body: &FunctionBody<'a>) {
        self.scan_stmts(&body.statements);
    }

    fn scan_stmts(&mut self, stmts: &[Statement<'a>]) {
        let saved = self.tr.active.len();
        for stmt in stmts {
            self.scan_stmt(stmt);
        }
        self.tr.active.truncate(saved);
    }

    fn scan_stmt_claimed(&mut self, claims: Vec<Claim>, stmt: &Statement<'a>) {
        let saved = self.tr.push(claims);
        self.scan_stmt(stmt);
        self.tr.active.truncate(saved);
    }

    fn scan_expr_claimed(
        &mut self,
        claims: Vec<Claim>,
        expr: &Expression<'a>,
        is_direct_event_handler: bool,
    ) {
        let saved = self.tr.push(claims);
        self.scan_expr(expr, false, is_direct_event_handler, None);
        self.tr.active.truncate(saved);
    }

    fn scan_local(
        &mut self,
        sym: Option<SymbolId>,
        name: &str,
        params: &FormalParameters<'a>,
        body: Option<&FunctionBody<'a>>,
    ) {
        let key = format!("{}#{name}", self.owner);
        if let Some(s) = sym {
            self.local_handlers.insert(s, key.clone());
        }
        let prev = self.tr.start_sub();
        self.scan_formal_params(params);
        if let Some(body) = body {
            self.scan_fn_body(body);
        }
        let sub_sites = self.tr.end_sub(prev);
        add_sites(self.fns, &self.file, key, sub_sites);
    }

    fn scan_stmt(&mut self, stmt: &Statement<'a>) {
        match stmt {
            Statement::BlockStatement(b) => self.scan_stmts(&b.body),
            Statement::ExpressionStatement(e) => {
                self.scan_expr(&e.expression, false, false, None);
                self.take_http_in_span(e.span);
            }
            Statement::ReturnStatement(r) => {
                if let Some(arg) = &r.argument {
                    self.scan_expr(arg, false, false, None);
                }
                self.take_http_in_span(r.span);
            }
            Statement::ThrowStatement(t) => {
                self.scan_expr(&t.argument, false, false, None);
                self.take_http_in_span(t.span);
            }
            Statement::IfStatement(ifs) => {
                self.scan_expr(&ifs.test, false, false, None);
                let (tc, ec) = CapVal::claims(self.eval_cap(&ifs.test), self.hide());
                self.scan_stmt_claimed(tc, &ifs.consequent);
                if let Some(alt) = &ifs.alternate {
                    self.scan_stmt_claimed(ec, alt);
                } else if stmt_always_exits(&ifs.consequent) {
                    self.tr.active.extend(ec);
                }
                self.take_http_in_span(ifs.span);
            }
            Statement::VariableDeclaration(v) => {
                for decl in &v.declarations {
                    if let Some(init) = &decl.init {
                        if !self.tr.in_handler
                            && let BindingPattern::BindingIdentifier(b) = &decl.id
                            && let Some(fn_like) = unwrap_hoc_fn(init)
                        {
                            let sym = b.symbol_id.get();
                            if let Some(s) = sym {
                                self.env.insert(s, None);
                            }
                            self.scan_local(sym, b.name.as_str(), fn_like.params(), fn_like.body());
                            continue;
                        }
                        let val = self.eval_web(init);
                        let rhs_is_client = matches!(val, Some(WebVal::Client));
                        self.scan_expr(init, false, false, None);
                        match &decl.id {
                            BindingPattern::BindingIdentifier(b) => {
                                if let Some(sym) = b.symbol_id.get() {
                                    self.env.insert(sym, val);
                                }
                            }
                            pattern => {
                                self.scan_binding_pattern(pattern, rhs_is_client, rhs_is_client);
                            }
                        }
                    } else {
                        self.scan_binding_pattern(&decl.id, false, false);
                    }
                }
                self.take_http_in_span(v.span);
            }
            Statement::FunctionDeclaration(f) => {
                if !self.tr.in_handler
                    && let Some(id) = &f.id
                {
                    let sym = id.symbol_id.get();
                    if let Some(s) = sym {
                        self.env.insert(s, None);
                    }
                    self.scan_local(sym, id.name.as_str(), &f.params, f.body.as_deref());
                } else {
                    self.scan_formal_params(&f.params);
                    if let Some(body) = &f.body {
                        self.scan_fn_body(body);
                    }
                }
                self.take_http_in_span(f.span);
            }
            Statement::TryStatement(t) => {
                self.scan_stmts(&t.block.body);
                if let Some(handler) = &t.handler {
                    if let Some(param) = &handler.param {
                        self.scan_binding_pattern(&param.pattern, false, false);
                    }
                    self.scan_stmts(&handler.body.body);
                }
                if let Some(fin) = &t.finalizer {
                    self.scan_stmts(&fin.body);
                }
                self.take_http_in_span(t.span);
            }
            Statement::SwitchStatement(s) => {
                self.scan_expr(&s.discriminant, false, false, None);
                for case in &s.cases {
                    if let Some(test) = &case.test {
                        self.scan_expr(test, false, false, None);
                    }
                    self.scan_stmts(&case.consequent);
                }
                self.take_http_in_span(s.span);
            }
            Statement::ForStatement(f) => {
                if let Some(init) = &f.init {
                    match init {
                        oxc_ast::ast::ForStatementInit::VariableDeclaration(v) => {
                            for d in &v.declarations {
                                if let Some(e) = &d.init {
                                    self.scan_expr(e, false, false, None);
                                }
                                self.scan_binding_pattern(&d.id, false, false);
                            }
                        }
                        other => {
                            if let Some(e) = other.as_expression() {
                                self.scan_expr(e, false, false, None);
                            }
                        }
                    }
                }
                if let Some(test) = &f.test {
                    self.scan_expr(test, false, false, None);
                }
                if let Some(update) = &f.update {
                    self.scan_expr(update, false, false, None);
                }
                self.scan_stmt(&f.body);
                self.take_http_in_span(f.span);
            }
            Statement::ForInStatement(f) => {
                self.scan_expr(&f.right, false, false, None);
                if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(v) = &f.left {
                    for d in &v.declarations {
                        self.scan_binding_pattern(&d.id, false, false);
                    }
                }
                self.scan_stmt(&f.body);
                self.take_http_in_span(f.span);
            }
            Statement::ForOfStatement(f) => {
                self.scan_expr(&f.right, false, false, None);
                if let oxc_ast::ast::ForStatementLeft::VariableDeclaration(v) = &f.left {
                    for d in &v.declarations {
                        self.scan_binding_pattern(&d.id, false, false);
                    }
                }
                self.scan_stmt(&f.body);
                self.take_http_in_span(f.span);
            }
            Statement::WhileStatement(w) => {
                self.scan_expr(&w.test, false, false, None);
                self.scan_stmt(&w.body);
                self.take_http_in_span(w.span);
            }
            Statement::DoWhileStatement(d) => {
                self.scan_stmt(&d.body);
                self.scan_expr(&d.test, false, false, None);
                self.take_http_in_span(d.span);
            }
            Statement::LabeledStatement(l) => {
                self.scan_stmt(&l.body);
                self.take_http_in_span(l.span);
            }
            _ => {
                self.take_http_in_span(stmt.span());
            }
        }
    }

    fn scan_member_access(
        &mut self,
        span: Span,
        object: &Expression<'a>,
        member: MemberKey<'_, 'a>,
        mode: ExprMode<'_>,
    ) {
        let (static_key, dynamic_key_expr) = match member {
            MemberKey::Static(k) => (Some(k), None),
            MemberKey::Dynamic(e) => (None, Some(e)),
        };
        let is_call_callee = mode.is_call_callee;
        let is_direct_event_handler = mode.is_direct_event_handler;
        let parent_member_key = mode.parent_member_key;
        let line = self.line_of(span.start);
        let recv_val = self.eval_web(object);
        let direct_or_call = is_call_callee || is_direct_event_handler;

        if let Some(key) = static_key {
            match recv_val {
                Some(WebVal::ClientGroup(group)) => {
                    if let Some(methods) = self.exports.http_groups.get(&group)
                        && methods.contains(key)
                    {
                        let target =
                            CallTarget::Fn("<http-client>".into(), format!("{group}.{key}"), false);
                        if direct_or_call {
                            self.tr.emit(line, target);
                        } else {
                            self.emit_detached(line, span.start, target);
                        }
                    } else if self.exports.http_client_methods.contains(key) && !is_ignored_web(key)
                    {
                        let target =
                            CallTarget::Fn("<http-client>".into(), format!("$client.{key}"), false);
                        if direct_or_call {
                            self.tr.emit(line, target);
                        } else {
                            self.emit_detached(line, span.start, target);
                        }
                    }
                    self.scan_expr(object, false, false, Some(key));
                    return;
                }
                _ => {
                    if self.exports.http_groups.contains_key(key)
                        && matches!(recv_val, Some(WebVal::Client | WebVal::ClientGroup(_)))
                    {
                        self.scan_expr(object, false, false, Some(key));
                        return;
                    }
                    if self.exports.http_client_methods.contains(key) && !is_ignored_web(key) {
                        let target =
                            CallTarget::Fn("<http-client>".into(), format!("$client.{key}"), false);
                        if direct_or_call {
                            self.tr.emit(line, target);
                        } else {
                            self.emit_detached(line, span.start, target);
                        }
                        self.scan_expr(object, false, false, Some(key));
                        return;
                    }
                    if is_direct_event_handler
                        && let Expression::Identifier(ns) = unwrap_expr(object)
                        && let Some(sym) = self.ref_symbol(ns)
                        && self.ns_imports.contains_key(&sym)
                    {
                        self.emit_ns_web(line, sym, key);
                        return;
                    }
                }
            }
            self.scan_expr(object, false, false, Some(key));
            return;
        }

        if let Some(key_expr) = dynamic_key_expr {
            if !is_num_expr(key_expr) {
                match recv_val {
                    Some(WebVal::Client) => {
                        if !self.exports.http_client_methods.is_empty() {
                            self.emit_detached_all_client_methods(line, span.start);
                        }
                        if parent_member_key.is_some() {
                            self.emit_detached_all_groups(line, span.start, parent_member_key);
                        } else if !is_call_callee {
                            self.emit_detached_all_groups(line, span.start, None);
                        }
                    }
                    Some(WebVal::ClientGroup(group)) => {
                        self.emit_detached_group_methods(line, span.start, &group);
                    }
                    _ => {}
                }
            }
            self.scan_expr(key_expr, false, false, None);
        }
        self.scan_expr(object, false, false, None);
    }

    fn scan_expr(
        &mut self,
        expr: &Expression<'a>,
        is_call_callee: bool,
        is_direct_event_handler: bool,
        parent_member_key: Option<&str>,
    ) {
        match expr {
            Expression::ParenthesizedExpression(p) => {
                self.scan_expr(
                    &p.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::TSAsExpression(a) => {
                self.scan_expr(
                    &a.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::TSNonNullExpression(n) => {
                self.scan_expr(
                    &n.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::TSSatisfiesExpression(s) => {
                self.scan_expr(
                    &s.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::TSTypeAssertion(t) => {
                self.scan_expr(
                    &t.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::TSInstantiationExpression(i) => {
                self.scan_expr(
                    &i.expression,
                    is_call_callee,
                    is_direct_event_handler,
                    parent_member_key,
                );
            }
            Expression::ChainExpression(c) => match &c.expression {
                ChainElement::StaticMemberExpression(m) => {
                    self.scan_member_access(
                        m.span,
                        &m.object,
                        MemberKey::Static(m.property.name.as_str()),
                        ExprMode {
                            is_call_callee,
                            is_direct_event_handler,
                            parent_member_key,
                        },
                    );
                }
                ChainElement::ComputedMemberExpression(m) => {
                    let key = m.static_property_name().map(|k| k.to_string());
                    let member = match key.as_deref() {
                        Some(k) => MemberKey::Static(k),
                        None => MemberKey::Dynamic(&m.expression),
                    };
                    self.scan_member_access(
                        m.span,
                        &m.object,
                        member,
                        ExprMode {
                            is_call_callee,
                            is_direct_event_handler,
                            parent_member_key,
                        },
                    );
                }
                ChainElement::CallExpression(call) => self.scan_call(call),
                ChainElement::TSNonNullExpression(n) => {
                    self.scan_expr(
                        &n.expression,
                        is_call_callee,
                        is_direct_event_handler,
                        parent_member_key,
                    );
                }
                ChainElement::PrivateFieldExpression(p) => {
                    self.scan_expr(&p.object, false, false, None);
                }
            },
            Expression::StaticMemberExpression(m) => {
                self.scan_member_access(
                    m.span,
                    &m.object,
                    MemberKey::Static(m.property.name.as_str()),
                    ExprMode {
                        is_call_callee,
                        is_direct_event_handler,
                        parent_member_key,
                    },
                );
            }
            Expression::ComputedMemberExpression(m) => {
                let key = m.static_property_name().map(|k| k.to_string());
                let member = match key.as_deref() {
                    Some(k) => MemberKey::Static(k),
                    None => MemberKey::Dynamic(&m.expression),
                };
                self.scan_member_access(
                    m.span,
                    &m.object,
                    member,
                    ExprMode {
                        is_call_callee,
                        is_direct_event_handler,
                        parent_member_key,
                    },
                );
            }
            Expression::SequenceExpression(seq) => {
                for item in &seq.expressions {
                    self.scan_expr(item, false, false, None);
                }
            }
            Expression::ConditionalExpression(c) => {
                let hide = self.hide();
                self.scan_expr(&c.test, false, false, None);
                let (tc, fc) = CapVal::claims(self.eval_cap(&c.test), hide);
                self.scan_expr_claimed(tc, &c.consequent, is_direct_event_handler);
                self.scan_expr_claimed(fc, &c.alternate, is_direct_event_handler);
            }
            Expression::LogicalExpression(l) => {
                let hide = self.hide();
                self.scan_expr(&l.left, false, false, None);
                match l.operator {
                    LogicalOperator::And => {
                        let (tc, _) = CapVal::claims(self.eval_cap(&l.left), hide);
                        self.scan_expr_claimed(tc, &l.right, false);
                    }
                    LogicalOperator::Or => {
                        let (_, fc) = CapVal::claims(self.eval_cap(&l.left), hide);
                        self.scan_expr_claimed(fc, &l.right, false);
                    }
                    LogicalOperator::Coalesce => {
                        self.scan_expr(&l.right, false, false, None);
                    }
                }
            }
            Expression::BinaryExpression(b) => {
                self.scan_expr(&b.left, false, false, None);
                self.scan_expr(&b.right, false, false, None);
            }
            Expression::UnaryExpression(u) => {
                self.scan_expr(&u.argument, false, false, None);
            }
            Expression::AwaitExpression(a) => {
                self.scan_expr(&a.argument, false, false, None);
            }
            Expression::UpdateExpression(_) => {}
            Expression::AssignmentExpression(a) => {
                let val = (a.operator == oxc_ast::ast::AssignmentOperator::Assign)
                    .then(|| self.eval_web(&a.right))
                    .flatten();
                let rhs_is_client = matches!(val, Some(WebVal::Client));
                self.scan_expr(&a.right, false, false, None);
                match &a.left {
                    AssignmentTarget::AssignmentTargetIdentifier(id) => {
                        if let Some(sym) = self.ref_symbol(id) {
                            self.env.insert(sym, val);
                        }
                    }
                    target => {
                        self.scan_assignment_target(target, rhs_is_client, rhs_is_client);
                    }
                }
                self.take_http_in_span(a.span);
            }
            Expression::CallExpression(call) => self.scan_call(call),
            Expression::NewExpression(new) => {
                self.scan_expr(&new.callee, true, false, None);
                for arg in &new.arguments {
                    self.scan_arg(arg);
                }
                self.take_http_in_span(new.span);
            }
            Expression::ArrowFunctionExpression(a) => {
                let saved = self.env.clone();
                self.scan_formal_params(&a.params);
                self.scan_fn_body(&a.body);
                self.env = saved;
            }
            Expression::FunctionExpression(f) => {
                let saved = self.env.clone();
                self.scan_formal_params(&f.params);
                if let Some(body) = &f.body {
                    self.scan_fn_body(body);
                }
                self.env = saved;
            }
            Expression::ObjectExpression(obj) => {
                for prop in &obj.properties {
                    match prop {
                        ObjectPropertyKind::ObjectProperty(p) => {
                            if p.computed {
                                self.scan_expr(p.key.to_expression(), false, false, None);
                            }
                            if self.in_query
                                && !self.tr.in_handler
                                && p.key.static_name().as_deref() == Some("queryFn")
                                && self.try_scan_query_fn(&p.value)
                            {
                                continue;
                            }
                            self.scan_expr(&p.value, false, false, None);
                        }
                        ObjectPropertyKind::SpreadProperty(sp) => {
                            self.scan_expr(&sp.argument, false, false, None);
                        }
                    }
                }
            }
            Expression::ArrayExpression(arr) => {
                for el in &arr.elements {
                    match el {
                        ArrayExpressionElement::SpreadElement(sp) => {
                            self.scan_expr(&sp.argument, false, false, None);
                        }
                        other => {
                            if let Some(e) = other.as_expression() {
                                self.scan_expr(e, false, false, None);
                            }
                        }
                    }
                }
            }
            Expression::TemplateLiteral(t) => {
                for e in &t.expressions {
                    self.scan_expr(e, false, false, None);
                }
            }
            Expression::TaggedTemplateExpression(t) => {
                self.scan_expr(&t.tag, true, false, None);
                for e in &t.quasi.expressions {
                    self.scan_expr(e, false, false, None);
                }
            }
            Expression::JSXElement(el) => self.scan_jsx_element(el),
            Expression::JSXFragment(fr) => self.scan_jsx_fragment(fr),
            Expression::Identifier(id) => {
                if is_direct_event_handler {
                    self.emit_web_ident(id);
                }
            }
            Expression::YieldExpression(y) => {
                if let Some(arg) = &y.argument {
                    self.scan_expr(arg, false, false, None);
                }
            }
            _ => {}
        }
    }

    fn scan_arg(&mut self, arg: &Argument<'a>) {
        match arg {
            Argument::SpreadElement(sp) => self.scan_expr(&sp.argument, false, false, None),
            other => {
                if let Some(e) = other.as_expression() {
                    self.scan_expr(e, false, false, None);
                }
            }
        }
    }

    fn try_scan_query_fn(&mut self, value: &Expression<'a>) -> bool {
        let Expression::ConditionalExpression(cond) = unwrap_expr(value) else {
            return false;
        };
        if !self.is_skip_token_expr(&cond.alternate) {
            return false;
        }
        let cons = unwrap_expr(&cond.consequent);
        if !matches!(
            cons,
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
        ) {
            return false;
        }
        let Some(guard) = self.eval_cap(&cond.test) else {
            return false;
        };
        self.scan_expr(&cond.test, false, false, None);
        let (active, _) = CapVal::claims(Some(guard), Some(UnavailableUiBehavior::Disabled));
        self.scan_expr_claimed(active, cons, false);
        true
    }

    fn scan_call(&mut self, call: &CallExpression<'a>) {
        let callee = unwrap_expr(&call.callee);
        let mut is_query_call = false;
        match callee {
            Expression::Identifier(id) => {
                self.emit_web_ident(id);
                if matches!(id.name.as_str(), "useQuery" | "useQueries")
                    && self.is_query_import_ident(id, id.name.as_str())
                {
                    is_query_call = true;
                }
            }
            Expression::StaticMemberExpression(m) => {
                if let Expression::Identifier(ns) = unwrap_expr(&m.object)
                    && let Some(sym) = self.ref_symbol(ns)
                    && self.ns_imports.contains_key(&sym)
                {
                    self.emit_ns_web(self.line_of(m.span.start), sym, m.property.name.as_str());
                } else {
                    self.scan_expr(callee, true, false, None);
                }
            }
            Expression::ComputedMemberExpression(_) => {
                self.scan_expr(callee, true, false, None);
            }
            _ => {
                self.scan_expr(callee, true, false, None);
            }
        }
        let outer_query = self.in_query;
        if is_query_call {
            self.in_query = true;
        }
        for arg in &call.arguments {
            self.scan_arg(arg);
        }
        self.in_query = outer_query;
        self.take_http_in_span(call.span);
    }

    fn scan_jsx_element(&mut self, el: &JSXElement<'a>) {
        let opening = &el.opening_element;
        let line = self.line_of(opening.span.start);
        match &opening.name {
            JSXElementName::IdentifierReference(id) => {
                if id
                    .name
                    .as_str()
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_uppercase())
                {
                    self.emit_web_ident(id);
                }
            }
            JSXElementName::MemberExpression(m) => {
                let mut cur = &m.object;
                while let oxc_ast::ast::JSXMemberExpressionObject::MemberExpression(inner) = cur {
                    cur = &inner.object;
                }
                if let oxc_ast::ast::JSXMemberExpressionObject::IdentifierReference(ns) = cur
                    && m.property
                        .name
                        .as_str()
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_uppercase())
                    && let Some(sym) = self.ref_symbol(ns)
                {
                    self.emit_ns_web(line, sym, m.property.name.as_str());
                }
            }
            _ => {}
        }

        let mut dis = Vec::new();
        let mut handlers: Vec<&Expression<'a>> = Vec::new();
        let mut other_exprs: Vec<&Expression<'a>> = Vec::new();
        for attr_item in &opening.attributes {
            match attr_item {
                JSXAttributeItem::SpreadAttribute(sp) => other_exprs.push(&sp.argument),
                JSXAttributeItem::Attribute(attr) => {
                    let name = match &attr.name {
                        JSXAttributeName::Identifier(id) => id.name.as_str(),
                        JSXAttributeName::NamespacedName(_) => continue,
                    };
                    let Some(JSXAttributeValue::ExpressionContainer(ec)) = &attr.value else {
                        continue;
                    };
                    let Some(expr) = ec.expression.as_expression() else {
                        continue;
                    };
                    if name == "disabled" || name == "aria-disabled" {
                        dis.extend(disabled_claims(name, self.eval_cap(expr)));
                        other_exprs.push(expr);
                    } else if is_event_prop(name) {
                        handlers.push(expr);
                    } else {
                        other_exprs.push(expr);
                    }
                }
            }
        }
        for expr in other_exprs {
            self.scan_expr(expr, false, false, None);
        }
        let prev_h = std::mem::replace(&mut self.tr.in_handler, true);
        let saved = self.tr.push(dis);
        for expr in handlers {
            let trimmed = unwrap_expr(expr);
            if let Expression::Identifier(id) = trimmed {
                self.emit_web_ident(id);
            } else {
                self.scan_expr(expr, false, true, None);
            }
        }
        self.tr.active.truncate(saved);
        self.tr.in_handler = prev_h;

        for child in &el.children {
            self.scan_jsx_child(child);
        }
    }

    fn scan_jsx_fragment(&mut self, fr: &JSXFragment<'a>) {
        for child in &fr.children {
            self.scan_jsx_child(child);
        }
    }

    fn scan_jsx_child(&mut self, child: &JSXChild<'a>) {
        match child {
            JSXChild::Text(_) => {}
            JSXChild::Element(el) => self.scan_jsx_element(el),
            JSXChild::Fragment(fr) => self.scan_jsx_fragment(fr),
            JSXChild::ExpressionContainer(ec) => {
                if !matches!(ec.expression, JSXExpression::EmptyExpression(_))
                    && let Some(expr) = ec.expression.as_expression()
                {
                    self.scan_expr(expr, false, false, None);
                }
            }
            JSXChild::Spread(sp) => self.scan_expr(&sp.expression, false, false, None),
        }
    }
}

fn stmt_always_exits(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
        Statement::BlockStatement(b) => b.body.iter().any(stmt_always_exits),
        Statement::IfStatement(ifs) => ifs
            .alternate
            .as_ref()
            .is_some_and(|alt| stmt_always_exits(&ifs.consequent) && stmt_always_exits(alt)),
        _ => false,
    }
}

fn is_event_prop(attr: &str) -> bool {
    attr.starts_with("on") && attr.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase)
}

fn is_ignored_web(name: &str) -> bool {
    "fetch|createFetcher|capabilityState|isCapabilityAvailable|hasCapability|useState|useEffect|useMemo|useCallback|useRef|encodeURIComponent|Boolean|String|Number|Array|Map|Set|void|console"
        .split('|')
        .any(|s| s == name)
}
