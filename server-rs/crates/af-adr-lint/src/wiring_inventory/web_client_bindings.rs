use std::collections::{BTreeMap, BTreeSet, HashSet};

use oxc_ast::{
    AstKind,
    ast::{
        AssignmentTarget, AssignmentTargetProperty, BindingPattern, Expression,
        IdentifierReference, JSXAttributeName, JSXElementName, ObjectPropertyKind, Statement,
    },
};
use oxc_semantic::{NodeId, Semantic, SymbolId};
use oxc_span::{GetSpan, Span};

use super::cap_guards::{CallTarget, Site};
use crate::lexer::LexedFile;

type Groups = BTreeMap<String, BTreeSet<String>>;

const SAFE_GLOBAL_NAMES: &[&str] = &[
    "AbortController",
    "Array",
    "Blob",
    "Boolean",
    "Date",
    "Error",
    "Headers",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "Request",
    "Response",
    "Set",
    "String",
    "TextDecoder",
    "TypeError",
    "URL",
    "URLSearchParams",
    "Uint8Array",
    "console",
    "decodeURIComponent",
    "encodeURIComponent",
    "fetch",
    "undefined",
];

const SAFE_GLOBAL_CTORS: &[&str] = &[
    "AbortController",
    "Blob",
    "Date",
    "Error",
    "Headers",
    "Map",
    "Request",
    "Response",
    "Set",
    "TextDecoder",
    "TypeError",
    "URL",
    "URLSearchParams",
    "Uint8Array",
];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Value<'a> {
    Client,
    Property,
    Group(&'a str),
    ClientMethod(&'a str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Forward,
    Discard,
    Escape,
}

fn client_name(name: &str) -> bool {
    matches!(name, "client" | "api") || name.ends_with("Client")
}

fn member(kind: AstKind<'_>) -> Option<(Span, Option<&str>)> {
    match kind {
        AstKind::StaticMemberExpression(m) => {
            Some((m.object.span(), Some(m.property.name.as_str())))
        }
        AstKind::ComputedMemberExpression(m) => Some((
            m.object.span(),
            m.static_property_name().map(|s| s.as_str()),
        )),
        _ => None,
    }
}

fn in_module_spans(fn_spans: &[(u32, u32)], offset: u32) -> bool {
    !fn_spans.iter().any(|&(s, e)| offset >= s && offset < e)
}

fn unwrap_expr<'a>(mut expr: &'a Expression<'a>) -> &'a Expression<'a> {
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

pub(super) fn module_client_sites_with_semantic(
    semantic: &Semantic<'_>,
    fn_spans: &[(u32, u32)],
    groups: &Groups,
    client_methods: &BTreeSet<String>,
    lex: &LexedFile,
) -> Vec<Site> {
    if groups.is_empty() && client_methods.is_empty() {
        return Vec::new();
    }
    let nodes = semantic.nodes();
    let mut walk = Walk {
        semantic,
        groups,
        client_methods,
        lex,
        fn_spans,
        pending: Vec::new(),
        followed: HashSet::new(),
        sites: Vec::new(),
    };
    for node in nodes.iter() {
        let kind = node.kind();
        if !matches!(
            kind,
            AstKind::IdentifierReference(_)
                | AstKind::StaticMemberExpression(_)
                | AstKind::ComputedMemberExpression(_)
        ) {
            continue;
        }
        if !in_module_spans(fn_spans, kind.span().start) && !walk.writes_module_binding(node.id()) {
            continue;
        }
        if let AstKind::IdentifierReference(id) = kind {
            if (client_name(&id.name) || walk.ref_is_client_factory_import(id))
                && !walk.cache_client(id)
                && !walk.local_non_group_client(id)
                && id.reference_id.get().is_some_and(|r| {
                    let reference = semantic.scoping().get_reference(r);
                    reference.is_read()
                        && !reference.is_type()
                        && !reference.flags().is_value_as_type()
                })
            {
                walk.pending.push((node.id(), Value::Client));
            }
        } else if let Some((_, Some(key))) = member(kind) {
            if matches!(nodes.parent_kind(node.id()), AstKind::AssignmentExpression(a) if a.left.span() == kind.span() && !a.operator.is_logical())
            {
                continue;
            }
            if client_name(key) {
                let origin = if key == "api" {
                    Value::Property
                } else {
                    Value::Client
                };
                walk.pending.push((node.id(), origin));
            } else if let Some((group, methods)) = groups.get_key_value(key)
                && let Some((object, Some(method))) = member(nodes.parent_kind(node.id()))
                && object == kind.span()
                && methods.contains(method)
            {
                walk.pending.push((node.id(), Value::Group(group)));
            } else if let Some(method) = client_methods.get(key) {
                walk.record(node.id(), Value::ClientMethod(method), None);
            }
        }
    }
    let mut visited = HashSet::new();
    while let Some((id, value)) = walk.pending.pop() {
        if visited.insert((id, value)) {
            walk.advance(id, value);
        }
    }
    walk.sites
}

struct Walk<'a, 's> {
    semantic: &'s Semantic<'a>,
    groups: &'s Groups,
    client_methods: &'s BTreeSet<String>,
    lex: &'s LexedFile,
    fn_spans: &'s [(u32, u32)],
    pending: Vec<(NodeId, Value<'s>)>,
    followed: HashSet<(SymbolId, Value<'s>)>,
    sites: Vec<Site>,
}

impl<'s> Walk<'_, 's> {
    fn record(&mut self, id: NodeId, value: Value<'s>, key: Option<&str>) {
        let line = self
            .lex
            .line_of_offset(self.semantic.nodes().kind(id).span().start as usize);
        if let Value::ClientMethod(name) = value {
            self.sites.push((
                line,
                CallTarget::Fn("<http-client>".into(), format!("$client.{name}"), false),
                vec![],
            ));
            return;
        }
        for (group, methods) in self.groups {
            if let Value::Group(name) = value
                && group != name
            {
                continue;
            }
            let known = key.filter(|k| methods.contains(*k));
            for method in methods {
                if known.is_none_or(|k| k == method) {
                    self.sites.push((
                        line,
                        CallTarget::Fn("<http-client>".into(), format!("{group}.{method}"), false),
                        vec![],
                    ));
                }
            }
        }
        if matches!(value, Value::Client | Value::Property) {
            let known = key.filter(|k| self.client_methods.contains(*k));
            for method in self.client_methods {
                if known.is_none_or(|k| k == method) {
                    self.sites.push((
                        line,
                        CallTarget::Fn("<http-client>".into(), format!("$client.{method}"), false),
                        vec![],
                    ));
                }
            }
        }
    }

    fn destructured(&mut self, id: NodeId, key: Option<&str>) {
        match key {
            None => self.record(id, Value::Client, None),
            Some(key) if client_name(key) || Self::is_client_factory_name(key) => {
                self.record(id, Value::Client, None)
            }
            Some(key) => {
                if let Some((group, _)) = self.groups.get_key_value(key) {
                    self.record(id, Value::Group(group), None);
                }
                if let Some(method) = self.client_methods.get(key) {
                    self.record(id, Value::ClientMethod(method), None);
                }
            }
        }
    }

    fn imported(&self, ident: &IdentifierReference<'_>, source: &str, name: &str) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = ident
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        let nodes = self.semantic.nodes();
        let decl = scope.symbol_declaration(symbol);
        matches!(nodes.kind(decl), AstKind::ImportSpecifier(spec) if spec.imported.name() == name)
            && matches!(nodes.parent_kind(decl), AstKind::ImportDeclaration(import) if import.source.value == source)
    }

    fn cache_client(&self, id: &IdentifierReference<'_>) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        let decl = self.semantic.nodes().kind(scope.symbol_declaration(symbol));
        let ctor = match decl {
            AstKind::VariableDeclarator(var)
                if matches!(&var.id, BindingPattern::BindingIdentifier(binding) if binding.symbol_id.get() == Some(symbol))
                    && !scope.symbol_is_mutated(symbol) =>
            {
                let Some(Expression::NewExpression(new)) = &var.init else {
                    return false;
                };
                let Expression::Identifier(ctor) = &new.callee else {
                    return false;
                };
                ctor
            }
            AstKind::ImportSpecifier(_) => id,
            _ => return false,
        };
        self.imported(ctor, "@tanstack/react-query", "QueryClient")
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

    fn ref_is_client_import(&self, id: &IdentifierReference<'_>) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        let nodes = self.semantic.nodes();
        let decl_id = scope.symbol_declaration(symbol);
        let import_src = match nodes.parent_kind(decl_id) {
            AstKind::ImportDeclaration(import) => import.source.value.as_str(),
            _ => return false,
        };
        if Self::is_client_module_source(import_src) {
            return true;
        }
        matches!(
            nodes.kind(decl_id),
            AstKind::ImportSpecifier(spec)
                if Self::is_client_factory_name(spec.imported.name().as_str())
        )
    }

    fn ref_is_client_factory_import(&self, id: &IdentifierReference<'_>) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        let nodes = self.semantic.nodes();
        let decl_id = scope.symbol_declaration(symbol);
        let import_src = match nodes.parent_kind(decl_id) {
            AstKind::ImportDeclaration(import) => import.source.value.as_str(),
            _ => return false,
        };
        match nodes.kind(decl_id) {
            AstKind::ImportSpecifier(spec) => {
                Self::is_client_factory_name(spec.imported.name().as_str())
            }
            AstKind::ImportDefaultSpecifier(_) | AstKind::ImportNamespaceSpecifier(_) => {
                Self::is_client_module_source(import_src)
            }
            _ => false,
        }
    }

    fn ref_is_any_import(&self, id: &IdentifierReference<'_>) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        matches!(
            self.semantic.nodes().kind(scope.symbol_declaration(symbol)),
            AstKind::ImportSpecifier(_)
                | AstKind::ImportDefaultSpecifier(_)
                | AstKind::ImportNamespaceSpecifier(_)
        )
    }

    fn is_safe_non_group_import_usage(
        &self,
        node_id: NodeId,
        id: &IdentifierReference<'_>,
    ) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        let nodes = self.semantic.nodes();
        let decl_id = scope.symbol_declaration(symbol);
        let AstKind::ImportDeclaration(import) = nodes.parent_kind(decl_id) else {
            return false;
        };
        let import_src = import.source.value.as_str();
        if import_src == "zod" {
            return true;
        }
        let AstKind::ImportSpecifier(spec) = nodes.kind(decl_id) else {
            return false;
        };
        let imported = spec.imported.name().as_str();
        let parent = nodes.parent_kind(node_id);
        if import_src == "@/lib/api/origin" && imported == "serverOrigin" {
            return !matches!(parent, AstKind::CallExpression(c) if unwrap_expr(&c.callee).span() == id.span)
                && !matches!(parent, AstKind::NewExpression(n) if unwrap_expr(&n.callee).span() == id.span);
        }
        import_src == "@/lib/api/http"
            && imported == "ApiRequestError"
            && matches!(parent, AstKind::NewExpression(n) if unwrap_expr(&n.callee).span() == id.span)
    }

    fn is_non_group_factory_fn(&self, callee_sym: SymbolId) -> bool {
        let mut visited_fns = HashSet::new();
        let mut visited_spans = HashSet::new();
        self.is_non_group_factory_fn_inner(callee_sym, &mut visited_fns, &mut visited_spans, true)
    }

    fn is_safe_span(
        &self,
        span: Span,
        enclosing_span: Span,
        visited_fns: &mut HashSet<SymbolId>,
        visited_spans: &mut HashSet<(u32, u32)>,
    ) -> bool {
        if !visited_spans.insert((span.start, span.end)) {
            return true;
        }
        let nodes = self.semantic.nodes();
        let scope = self.semantic.scoping();
        let mut nested_fns = Vec::new();
        let mut nested_consts = Vec::new();
        for node in nodes.iter() {
            let kind = node.kind();
            let node_span = kind.span();
            if node_span.start < span.start || node_span.end > span.end {
                continue;
            }
            match kind {
                AstKind::ThisExpression(_) => return false,
                AstKind::NewExpression(new) => {
                    let Expression::Identifier(callee) = unwrap_expr(&new.callee) else {
                        return false;
                    };
                    let sym = callee
                        .reference_id
                        .get()
                        .and_then(|r| scope.get_reference(r).symbol_id());
                    let ok = match sym {
                        Some(_) => self.imported(callee, "@/lib/api/http", "ApiRequestError"),
                        None => SAFE_GLOBAL_CTORS.contains(&callee.name.as_str()),
                    };
                    if !ok {
                        return false;
                    }
                }
                AstKind::CallExpression(call) => {
                    let callee = unwrap_expr(&call.callee);
                    match callee {
                        Expression::Identifier(id) => {
                            let sym = id
                                .reference_id
                                .get()
                                .and_then(|r| scope.get_reference(r).symbol_id());
                            let ok = match sym {
                                None => SAFE_GLOBAL_NAMES.contains(&id.name.as_str()),
                                Some(s) => {
                                    let decl_id = scope.symbol_declaration(s);
                                    if matches!(
                                        nodes.kind(decl_id),
                                        AstKind::ImportSpecifier(_)
                                            | AstKind::ImportDefaultSpecifier(_)
                                            | AstKind::ImportNamespaceSpecifier(_)
                                    ) {
                                        matches!(
                                            nodes.parent_kind(decl_id),
                                            AstKind::ImportDeclaration(import)
                                                if import.source.value == "zod"
                                        )
                                    } else {
                                        true
                                    }
                                }
                            };
                            if !ok {
                                return false;
                            }
                        }
                        Expression::StaticMemberExpression(m) => {
                            if !self.is_safe_member_receiver(&m.object, span, enclosing_span) {
                                return false;
                            }
                        }
                        Expression::ComputedMemberExpression(m) => {
                            if m.static_property_name().is_none()
                                && !matches!(m.expression, Expression::NumericLiteral(_))
                            {
                                return false;
                            }
                            if !self.is_safe_member_receiver(&m.object, span, enclosing_span) {
                                return false;
                            }
                        }
                        Expression::ChainExpression(c) => match &c.expression {
                            oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                                if !self.is_safe_member_receiver(&m.object, span, enclosing_span) {
                                    return false;
                                }
                            }
                            oxc_ast::ast::ChainElement::ComputedMemberExpression(m) => {
                                if m.static_property_name().is_none()
                                    && !matches!(m.expression, Expression::NumericLiteral(_))
                                {
                                    return false;
                                }
                                if !self.is_safe_member_receiver(&m.object, span, enclosing_span) {
                                    return false;
                                }
                            }
                            _ => return false,
                        },
                        _ => return false,
                    }
                }
                AstKind::IdentifierReference(id) => {
                    if id.reference_id.get().is_some_and(|r| {
                        let reference = scope.get_reference(r);
                        reference.is_type() || reference.flags().is_value_as_type()
                    }) {
                        continue;
                    }
                    if Self::is_client_factory_name(&id.name)
                        || client_name(&id.name)
                        || self.ref_is_client_import(id)
                    {
                        return false;
                    }
                    let Some(sym) = id
                        .reference_id
                        .get()
                        .and_then(|r| scope.get_reference(r).symbol_id())
                    else {
                        if !SAFE_GLOBAL_NAMES.contains(&id.name.as_str()) {
                            return false;
                        }
                        continue;
                    };
                    if self.ref_is_any_import(id) {
                        if !self.is_safe_non_group_import_usage(node.id(), id) {
                            return false;
                        }
                        continue;
                    }
                    let decl_id = scope.symbol_declaration(sym);
                    let decl_span = nodes.kind(decl_id).span();
                    let inside = (decl_span.start >= span.start && decl_span.end <= span.end)
                        || (decl_span.start >= enclosing_span.start
                            && decl_span.end <= enclosing_span.end);
                    if !inside {
                        match nodes.kind(decl_id) {
                            AstKind::Function(_) => nested_fns.push(sym),
                            AstKind::VariableDeclarator(var)
                                if matches!(
                                    nodes.parent_kind(decl_id),
                                    AstKind::VariableDeclaration(decl) if decl.kind.is_const()
                                ) && !scope.symbol_is_mutated(sym)
                                    && let Some(init) = &var.init =>
                            {
                                nested_consts.push(init.span());
                            }
                            _ => return false,
                        }
                    }
                }
                AstKind::StaticMemberExpression(m) => {
                    let key = m.property.name.as_str();
                    if client_name(key)
                        || self.groups.contains_key(key)
                        || self.client_methods.contains(key)
                    {
                        return false;
                    }
                }
                AstKind::ComputedMemberExpression(m) => {
                    if let Some(key) = m.static_property_name() {
                        if client_name(&key)
                            || self.groups.contains_key(key.as_ref())
                            || self.client_methods.contains(key.as_ref())
                        {
                            return false;
                        }
                    } else if !matches!(m.expression, Expression::NumericLiteral(_)) {
                        return false;
                    }
                }
                AstKind::ObjectProperty(p) => {
                    let Some(key) = p.key.static_name() else {
                        return false;
                    };
                    if client_name(&key)
                        || self.groups.contains_key(key.as_ref())
                        || self.client_methods.contains(key.as_ref())
                    {
                        return false;
                    }
                }
                _ => {}
            }
        }
        nested_fns
            .into_iter()
            .all(|sym| self.is_non_group_factory_fn_inner(sym, visited_fns, visited_spans, false))
            && nested_consts
                .into_iter()
                .all(|s| self.is_safe_span(s, s, visited_fns, visited_spans))
    }

    fn is_safe_member_receiver(
        &self,
        expr: &Expression<'_>,
        span: Span,
        enclosing_span: Span,
    ) -> bool {
        let mut cur = unwrap_expr(expr);
        loop {
            match cur {
                Expression::Identifier(id) => {
                    if Self::is_client_factory_name(&id.name)
                        || client_name(&id.name)
                        || self.ref_is_client_import(id)
                    {
                        return false;
                    }
                    let scope = self.semantic.scoping();
                    let Some(sym) = id
                        .reference_id
                        .get()
                        .and_then(|r| scope.get_reference(r).symbol_id())
                    else {
                        return SAFE_GLOBAL_NAMES.contains(&id.name.as_str());
                    };
                    if self.ref_is_any_import(id) {
                        return self.is_safe_import_zod(sym);
                    }
                    let decl_id = scope.symbol_declaration(sym);
                    let decl_span = self.semantic.nodes().kind(decl_id).span();
                    if (decl_span.start >= span.start && decl_span.end <= span.end)
                        || (decl_span.start >= enclosing_span.start
                            && decl_span.end <= enclosing_span.end)
                    {
                        return true;
                    }
                    if let AstKind::VariableDeclarator(var) = self.semantic.nodes().kind(decl_id)
                        && matches!(
                            self.semantic.nodes().parent_kind(decl_id),
                            AstKind::VariableDeclaration(d) if d.kind.is_const()
                        )
                        && !scope.symbol_is_mutated(sym)
                        && let Some(init) = &var.init
                        && self.expr_root_is_zod(init)
                    {
                        return true;
                    }
                    return false;
                }
                Expression::StaticMemberExpression(m) => cur = unwrap_expr(&m.object),
                Expression::ComputedMemberExpression(m) => cur = unwrap_expr(&m.object),
                Expression::ChainExpression(c) => match &c.expression {
                    oxc_ast::ast::ChainElement::StaticMemberExpression(m) => {
                        cur = unwrap_expr(&m.object);
                    }
                    oxc_ast::ast::ChainElement::ComputedMemberExpression(m) => {
                        cur = unwrap_expr(&m.object);
                    }
                    oxc_ast::ast::ChainElement::CallExpression(call) => {
                        cur = unwrap_expr(&call.callee);
                    }
                    _ => return false,
                },
                Expression::CallExpression(call) => cur = unwrap_expr(&call.callee),
                _ => return false,
            }
        }
    }

    fn is_safe_import_zod(&self, sym: SymbolId) -> bool {
        let decl_id = self.semantic.scoping().symbol_declaration(sym);
        matches!(
            self.semantic.nodes().parent_kind(decl_id),
            AstKind::ImportDeclaration(import) if import.source.value == "zod"
        )
    }

    fn expr_root_is_zod(&self, expr: &Expression<'_>) -> bool {
        let mut cur = unwrap_expr(expr);
        loop {
            match cur {
                Expression::Identifier(id) => {
                    return id
                        .reference_id
                        .get()
                        .and_then(|r| self.semantic.scoping().get_reference(r).symbol_id())
                        .is_some_and(|sym| self.is_safe_import_zod(sym));
                }
                Expression::StaticMemberExpression(m) => cur = unwrap_expr(&m.object),
                Expression::ComputedMemberExpression(m) => cur = unwrap_expr(&m.object),
                Expression::CallExpression(c) => cur = unwrap_expr(&c.callee),
                _ => return false,
            }
        }
    }

    fn is_non_group_factory_fn_inner(
        &self,
        callee_sym: SymbolId,
        visited_fns: &mut HashSet<SymbolId>,
        visited_spans: &mut HashSet<(u32, u32)>,
        require_object_return: bool,
    ) -> bool {
        if !visited_fns.insert(callee_sym) {
            return true;
        }
        let nodes = self.semantic.nodes();
        let scope = self.semantic.scoping();
        let AstKind::Function(func) = nodes.kind(scope.symbol_declaration(callee_sym)) else {
            return false;
        };
        let Some(body) = &func.body else {
            return false;
        };
        if require_object_return {
            let mut saw_return = false;
            for stmt in &body.statements {
                match stmt {
                    Statement::FunctionDeclaration(_)
                    | Statement::VariableDeclaration(_)
                    | Statement::ExpressionStatement(_) => {}
                    Statement::ReturnStatement(ret) => {
                        let Some(Expression::ObjectExpression(obj)) =
                            ret.argument.as_ref().map(unwrap_expr)
                        else {
                            return false;
                        };
                        for prop in &obj.properties {
                            let ObjectPropertyKind::ObjectProperty(p) = prop else {
                                return false;
                            };
                            let Some(key) = p.key.static_name() else {
                                return false;
                            };
                            if client_name(&key)
                                || self.groups.contains_key(key.as_ref())
                                || self.client_methods.contains(key.as_ref())
                            {
                                return false;
                            }
                            if !matches!(
                                unwrap_expr(&p.value),
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                            ) {
                                return false;
                            }
                        }
                        saw_return = true;
                    }
                    _ => return false,
                }
            }
            if !saw_return {
                return false;
            }
        }
        self.is_safe_span(body.span, func.span, visited_fns, visited_spans)
    }

    fn local_non_group_client(&self, id: &IdentifierReference<'_>) -> bool {
        let scope = self.semantic.scoping();
        let Some(symbol) = id
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        if scope.symbol_is_mutated(symbol) {
            return false;
        }
        let nodes = self.semantic.nodes();
        let decl_id = scope.symbol_declaration(symbol);
        if matches!(nodes.kind(decl_id), AstKind::Function(_)) {
            return self.is_non_group_factory_fn(symbol);
        }
        let AstKind::VariableDeclarator(var) = nodes.kind(decl_id) else {
            return false;
        };
        if !matches!(
            nodes.parent_kind(decl_id),
            AstKind::VariableDeclaration(decl) if decl.kind.is_const()
        ) || !matches!(
            &var.id,
            BindingPattern::BindingIdentifier(binding) if binding.symbol_id.get() == Some(symbol)
        ) {
            return false;
        }
        let Some(Expression::CallExpression(call)) = &var.init else {
            return false;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return false;
        };
        let Some(callee_sym) = callee
            .reference_id
            .get()
            .and_then(|r| scope.get_reference(r).symbol_id())
        else {
            return false;
        };
        if !self.is_non_group_factory_fn(callee_sym) {
            return false;
        }
        for reference in self.semantic.symbol_references(symbol) {
            let at = reference.node_id();
            let parent = nodes.parent_kind(at);
            if matches!(member(parent), Some((object, _)) if object == nodes.kind(at).span()) {
                let grandparent = nodes.parent_kind(nodes.parent_id(at));
                if matches!(grandparent, AstKind::AssignmentExpression(a) if a.left.span() == parent.span())
                {
                    return false;
                }
            }
        }
        true
    }

    fn writes_module_binding(&self, id: NodeId) -> bool {
        let nodes = self.semantic.nodes();
        let scope = self.semantic.scoping();
        for parent in nodes.ancestor_kinds(id) {
            match parent {
                AstKind::AssignmentExpression(expr) => {
                    if let AssignmentTarget::AssignmentTargetIdentifier(lhs) = &expr.left
                        && let Some(symbol) = lhs
                            .reference_id
                            .get()
                            .and_then(|r| scope.get_reference(r).symbol_id())
                        && in_module_spans(
                            self.fn_spans,
                            nodes.kind(scope.symbol_declaration(symbol)).span().start,
                        )
                    {
                        return true;
                    }
                }
                AstKind::FunctionBody(_) | AstKind::Program(_) => break,
                _ => {}
            }
        }
        false
    }

    fn injected(&self, id: NodeId) -> bool {
        let nodes = self.semantic.nodes();
        let parent = nodes.parent_id(id);
        match nodes.kind(parent) {
            AstKind::CallExpression(call) => {
                matches!(&call.callee, Expression::Identifier(f) if self.imported(f, "@/lib/realtime", "startRealtime"))
            }
            AstKind::JSXExpressionContainer(_) => {
                let attr = nodes.parent_id(parent);
                matches!(nodes.kind(attr), AstKind::JSXAttribute(a) if matches!(&a.name, JSXAttributeName::Identifier(key) if key.name == "client"))
                    && matches!(nodes.parent_kind(attr), AstKind::JSXOpeningElement(tag)
                        if matches!(&tag.name, JSXElementName::IdentifierReference(f)
                            if self.imported(f,"@/lib/api","ClientProvider") || self.imported(f,"@tanstack/react-query","QueryClientProvider")))
            }
            _ => false,
        }
    }

    fn usage(&self, id: NodeId) -> Use {
        let nodes = self.semantic.nodes();
        let span = nodes.kind(id).span();
        let parent = nodes.parent_id(id);
        match nodes.kind(parent) {
            AstKind::LogicalExpression(expr)
                if expr.operator.is_and() && expr.left.span() == span =>
            {
                Use::Discard
            }
            AstKind::AssignmentExpression(expr)
                if expr.left.span() == span && expr.operator.is_logical() =>
            {
                Use::Forward
            }
            AstKind::ParenthesizedExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSInstantiationExpression(_)
            | AstKind::ChainExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::LogicalExpression(_) => Use::Forward,
            AstKind::SequenceExpression(expr) => {
                if expr
                    .expressions
                    .last()
                    .is_some_and(|last| last.span() == span)
                {
                    Use::Forward
                } else {
                    Use::Discard
                }
            }
            AstKind::IfStatement(stmt) if stmt.test.span() == span => Use::Discard,
            AstKind::WhileStatement(stmt) if stmt.test.span() == span => Use::Discard,
            AstKind::DoWhileStatement(stmt) if stmt.test.span() == span => Use::Discard,
            AstKind::ForStatement(stmt)
                if stmt.test.as_ref().is_some_and(|test| test.span() == span) =>
            {
                Use::Discard
            }
            AstKind::UnaryExpression(expr)
                if expr.operator.is_not()
                    || expr.operator.is_typeof()
                    || expr.operator.is_void() =>
            {
                Use::Discard
            }
            AstKind::BinaryExpression(expr) if expr.operator.is_equality() => Use::Discard,
            AstKind::ConditionalExpression(expr) if expr.test.span() == span => Use::Discard,
            AstKind::ConditionalExpression(_) => Use::Forward,
            AstKind::ExpressionStatement(_) => {
                let body = nodes.parent_id(parent);
                if matches!(nodes.kind(body), AstKind::FunctionBody(_))
                    && matches!(nodes.parent_kind(body), AstKind::ArrowFunctionExpression(f) if f.expression)
                {
                    Use::Escape
                } else {
                    Use::Discard
                }
            }
            _ => Use::Escape,
        }
    }

    fn bind(&mut self, id: NodeId, value: Value<'s>, symbol: Option<SymbolId>, result_used: bool) {
        let Some(symbol) = symbol else {
            self.record(id, value, None);
            return;
        };
        if !self.followed.insert((symbol, value)) {
            return;
        }
        let nodes = self.semantic.nodes();
        let decl = self.semantic.scoping().symbol_declaration(symbol);
        let exported = matches!(
            nodes.parent_kind(nodes.parent_id(decl)),
            AstKind::ExportNamedDeclaration(_)
        );
        let mut read = false;
        for reference in self.semantic.symbol_references(symbol) {
            if reference.is_type() || reference.flags().is_value_as_type() {
                continue;
            }
            let at = reference.node_id();
            if reference.is_write() {
                if !reference.is_read() {
                    continue;
                }
                let assignment = nodes.parent_id(at);
                if matches!(nodes.kind(assignment), AstKind::AssignmentExpression(expr) if expr.left.span() == nodes.kind(at).span())
                {
                    if self.usage(assignment) != Use::Discard {
                        self.pending.push((assignment, value));
                        read = true;
                    }
                } else {
                    self.record(at, value, None);
                }
                continue;
            }
            if !matches!(value, Value::Group(_))
                && !in_module_spans(self.fn_spans, nodes.kind(at).span().start)
                && !self.writes_module_binding(at)
                && matches!(
                    self.semantic.scoping().symbol_name(symbol),
                    "client" | "api"
                )
                && matches!(member(nodes.parent_kind(at)), Some((object, Some(_))) if object == nodes.kind(at).span())
            {
                continue;
            }
            read = true;
            self.pending.push((at, value));
        }
        if exported || (matches!(value, Value::Group(_)) && !read && !result_used) {
            self.record(id, value, None);
        }
    }

    fn destructure_binding_pattern(&mut self, id: NodeId, pattern: &BindingPattern<'_>) {
        match pattern {
            BindingPattern::ObjectPattern(obj) => {
                for prop in &obj.properties {
                    self.destructured(id, prop.key.static_name().as_deref());
                    self.destructure_binding_pattern(id, &prop.value);
                }
                if obj.rest.is_some() {
                    self.record(id, Value::Client, None);
                }
            }
            BindingPattern::ArrayPattern(arr) => {
                for elem in arr.elements.iter().flatten() {
                    self.destructure_binding_pattern(id, elem);
                }
                if arr.rest.is_some() {
                    self.record(id, Value::Client, None);
                }
            }
            BindingPattern::AssignmentPattern(assign) => {
                self.destructure_binding_pattern(id, &assign.left);
            }
            BindingPattern::BindingIdentifier(_) => {}
        }
    }

    fn advance(&mut self, id: NodeId, value: Value<'s>) {
        let nodes = self.semantic.nodes();
        let span = nodes.kind(id).span();
        let parent = nodes.parent_id(id);
        let kind = nodes.kind(parent);
        if let Some((object, key)) = member(kind)
            && object == span
        {
            match (value, key) {
                (Value::Client | Value::Property, Some(key)) => {
                    if Self::is_client_factory_name(key) {
                        self.pending.push((parent, Value::Client));
                    }
                    if let Some((group, _)) = self.groups.get_key_value(key) {
                        self.pending.push((parent, Value::Group(group)));
                    }
                    if let Some(method) = self.client_methods.get(key) {
                        self.record(parent, Value::ClientMethod(method), None);
                    }
                }
                _ => self.record(parent, value, key),
            }
            return;
        }
        match kind {
            AstKind::NewExpression(expr)
                if !matches!(value, Value::Group(_)) && expr.callee.span() == span =>
            {
                self.pending.push((parent, value));
            }
            AstKind::CallExpression(expr)
                if !matches!(value, Value::Group(_)) && expr.callee.span() == span =>
            {
                self.pending.push((parent, value));
            }
            AstKind::VariableDeclarator(var) => {
                if !matches!(value, Value::Group(_))
                    && matches!(&var.id, BindingPattern::ObjectPattern(_))
                {
                    self.destructure_binding_pattern(id, &var.id);
                    return;
                }
                let symbol = var
                    .id
                    .get_binding_identifier()
                    .and_then(|b| b.symbol_id.get());
                self.bind(id, value, symbol, false);
            }
            AstKind::AssignmentExpression(expr) if expr.right.span() == span => {
                match &expr.left {
                    AssignmentTarget::AssignmentTargetIdentifier(ident) => {
                        let symbol = ident
                            .reference_id
                            .get()
                            .and_then(|r| self.semantic.scoping().get_reference(r).symbol_id());
                        self.bind(id, value, symbol, self.usage(parent) != Use::Discard);
                    }
                    AssignmentTarget::ObjectAssignmentTarget(pattern)
                        if !matches!(value, Value::Group(_)) =>
                    {
                        for prop in &pattern.properties {
                            match prop {
                                AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => {
                                    self.destructured(id, Some(&p.binding.name))
                                }
                                AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                                    self.destructured(id, p.name.static_name().as_deref())
                                }
                            }
                        }
                        if pattern.rest.is_some() {
                            self.record(id, value, None);
                        }
                    }
                    AssignmentTarget::StaticMemberExpression(dest)
                        if value == Value::Property
                            && matches!(dest.object, Expression::ThisExpression(_))
                            && dest.property.name == "api" => {}
                    _ => self.record(id, value, None),
                }
                self.pending.push((parent, value));
            }
            _ => match self.usage(id) {
                Use::Forward => self.pending.push((parent, value)),
                Use::Discard => {}
                Use::Escape if !matches!(value, Value::Group(_)) && self.injected(id) => {}
                Use::Escape => self.record(id, value, None),
            },
        }
    }
}
