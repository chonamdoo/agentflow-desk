"""The public entry points."""

from __future__ import annotations

from exprkit.env import CONSTANTS
from exprkit.evaluator import Evaluator
from exprkit.formatter import to_source
from exprkit.nodes import Node
from exprkit.parser import parse as _parse


def parse(text: str) -> Node:
    """Parse expression text into a syntax tree."""
    return _parse(text)


def evaluate(text: str, **variables):
    """Evaluate expression text with the given variables (plus pi, e, true, false)."""
    return Evaluator(CONSTANTS.child(variables)).eval(_parse(text))


def format_expr(text: str) -> str:
    """Normalise expression text: single spaces around binary operators, minimal parentheses."""
    return to_source(_parse(text))
