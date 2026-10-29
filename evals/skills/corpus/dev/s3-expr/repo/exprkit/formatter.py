"""Syntax tree -> source text with the fewest parentheses that keep its meaning."""

from __future__ import annotations

from exprkit import tables
from exprkit.nodes import Binary, Call, Node, Num, Unary, Var

ATOM_BP = 1000


def _bp(node: Node) -> int:
    if isinstance(node, Binary):
        return tables.INFIX_BP[node.op]
    if isinstance(node, Unary):
        return tables.PREFIX_BP[node.op]
    return ATOM_BP


def _wrap(text: str, needed: bool) -> str:
    return f"({text})" if needed else text


def to_source(node: Node) -> str:
    if isinstance(node, Num):
        return repr(node.value)
    if isinstance(node, Var):
        return node.name
    if isinstance(node, Call):
        return f"{node.name}({', '.join(to_source(a) for a in node.args)})"
    if isinstance(node, Unary):
        inner = to_source(node.operand)
        sep = " " if node.op.isalpha() else ""
        return f"{node.op}{sep}{_wrap(inner, _bp(node.operand) < _bp(node))}"
    if isinstance(node, Binary):
        bp = _bp(node)
        right_assoc = tables.ASSOC[node.op] == "right"
        left_needs = _bp(node.left) < bp or (_bp(node.left) == bp and right_assoc)
        right_needs = _bp(node.right) < bp or (_bp(node.right) == bp and not right_assoc)
        left = _wrap(to_source(node.left), left_needs)
        right = _wrap(to_source(node.right), right_needs)
        return f"{left} {node.op} {right}"
    raise TypeError(f"not a node: {node!r}")
