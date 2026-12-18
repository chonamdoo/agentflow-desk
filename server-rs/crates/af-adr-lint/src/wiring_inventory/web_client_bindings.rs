use std::collections::{BTreeMap, BTreeSet, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::{
    AstKind,
    ast::{AssignmentTarget, AssignmentTargetProperty, BindingPattern, Expression},
};
use oxc_parser::Parser;
use oxc_semantic::{NodeId, Semantic, SemanticBuilder, SymbolId};
use oxc_span::{GetSpan, SourceType, Span};

use super::cap_guards::{CallTarget, Site};
use crate::lexer::LexedFile;

type Groups = BTreeMap<String, BTreeSet<String>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Value<'a> {
    Client,
    Property,
    Group(&'a str),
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

pub(super) fn module_client_sites(
    src: &str,
    path: &str,
    module: &BTreeSet<usize>,
    groups: &Groups,
    lex: &LexedFile,
) -> Result<Vec<Site>, String> {
    if groups.is_empty() || module.is_empty() {
        return Ok(Vec::new());
    }
    let allocator = Allocator::default();
    let ty = SourceType::from_path(path).map_err(|e| format!("{path}: {e}"))?;
    let parsed = Parser::new(&allocator, src, ty).parse();
    if let Some(error) = parsed.errors.first() {
        return Err(format!("{path}: {error}"));
    }
    let semantic = SemanticBuilder::new().build(&parsed.program).semantic;
    let nodes = semantic.nodes();
    let mut walk = Walk {
        semantic: &semantic,
        groups,
        lex,
        module,
        pending: Vec::new(),
        followed: HashSet::new(),
        sites: Vec::new(),
    };
    for node in nodes.iter() {
        let kind = node.kind();
        if !module.contains(&(kind.span().start as usize)) {
            continue;
        }
        if let AstKind::IdentifierReference(id) = kind {
            if client_name(&id.name) {
                walk.pending.push((node.id(), Value::Client));
            }
        } else if let Some((_, Some(key))) = member(kind) {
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
            }
        }
    }
    let mut visited = HashSet::new();
    while let Some((id, value)) = walk.pending.pop() {
        if visited.insert((id, value)) {
            walk.advance(id, value);
        }
    }
    Ok(walk.sites)
}

struct Walk<'a, 's> {
    semantic: &'s Semantic<'a>,
    groups: &'s Groups,
    lex: &'s LexedFile,
    module: &'s BTreeSet<usize>,
    pending: Vec<(NodeId, Value<'s>)>,
    followed: HashSet<(SymbolId, Value<'s>)>,
    sites: Vec<Site>,
}

impl<'s> Walk<'_, 's> {
    fn record(&mut self, id: NodeId, value: Value<'s>, key: Option<&str>) {
        let line = self
            .lex
            .line_of_offset(self.semantic.nodes().kind(id).span().start as usize);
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
    }

    fn destructured(&mut self, id: NodeId, key: Option<&str>) {
        match key {
            None => self.record(id, Value::Client, None),
            Some(key) if client_name(key) => self.record(id, Value::Client, None),
            Some(key) => {
                if let Some((group, _)) = self.groups.get_key_value(key) {
                    self.record(id, Value::Group(group), None);
                }
            }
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
            if !reference.is_read() || reference.is_type() || reference.flags().is_value_as_type() {
                continue;
            }
            let at = reference.node_id();
            if !matches!(value, Value::Group(_))
                && !self
                    .module
                    .contains(&(nodes.kind(at).span().start as usize))
            {
                continue;
            }
            if reference.is_write()
                && let AstKind::AssignmentExpression(expr) = nodes.parent_kind(at)
                && expr.operator.is_logical()
                && expr.left.span() == nodes.kind(at).span()
            {
                let assignment = nodes.parent_id(at);
                if !matches!(
                    nodes.parent_kind(assignment),
                    AstKind::ExpressionStatement(_)
                ) {
                    self.pending.push((assignment, value));
                    read = true;
                }
            } else {
                read = true;
                self.pending.push((at, value));
            }
        }
        if matches!(value, Value::Group(_)) && ((!read && !result_used) || exported) {
            self.record(id, value, None);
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
                    if let Some((group, _)) = self.groups.get_key_value(key) {
                        self.pending.push((parent, Value::Group(group)));
                    }
                }
                _ => self.record(parent, value, key),
            }
            return;
        }
        match kind {
            AstKind::ParenthesizedExpression(_)
            | AstKind::TSAsExpression(_)
            | AstKind::TSNonNullExpression(_)
            | AstKind::TSSatisfiesExpression(_)
            | AstKind::TSTypeAssertion(_)
            | AstKind::TSInstantiationExpression(_)
            | AstKind::ChainExpression(_)
            | AstKind::AwaitExpression(_)
            | AstKind::LogicalExpression(_) => {}
            AstKind::SequenceExpression(expr) => {
                if expr
                    .expressions
                    .last()
                    .is_none_or(|last| last.span() != span)
                {
                    return;
                }
            }
            AstKind::ConditionalExpression(expr) => {
                if expr.test.span() == span {
                    return;
                }
            }
            AstKind::NewExpression(expr)
                if !matches!(value, Value::Group(_)) && expr.callee.span() == span => {}
            AstKind::CallExpression(expr)
                if !matches!(value, Value::Group(_)) && expr.callee.span() == span => {}
            AstKind::VariableDeclarator(var) => {
                if !matches!(value, Value::Group(_))
                    && let BindingPattern::ObjectPattern(pattern) = &var.id
                {
                    for prop in &pattern.properties {
                        self.destructured(id, prop.key.static_name().as_deref());
                    }
                    if pattern.rest.is_some() {
                        self.record(id, value, None);
                    }
                    return;
                }
                let symbol = var
                    .id
                    .get_binding_identifier()
                    .and_then(|b| b.symbol_id.get());
                self.bind(id, value, symbol, false);
                return;
            }
            AstKind::AssignmentExpression(expr) if expr.right.span() == span => {
                match &expr.left {
                    AssignmentTarget::AssignmentTargetIdentifier(ident) => {
                        let symbol = ident
                            .reference_id
                            .get()
                            .and_then(|r| self.semantic.scoping().get_reference(r).symbol_id());
                        self.bind(
                            id,
                            value,
                            symbol,
                            !matches!(nodes.parent_kind(parent), AstKind::ExpressionStatement(_)),
                        );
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
                if matches!(nodes.parent_kind(parent), AstKind::ExpressionStatement(_)) {
                    return;
                }
            }
            _ => {
                if matches!(value, Value::Group(_)) {
                    self.record(id, value, None);
                }
                return;
            }
        }
        self.pending.push((parent, value));
    }
}
