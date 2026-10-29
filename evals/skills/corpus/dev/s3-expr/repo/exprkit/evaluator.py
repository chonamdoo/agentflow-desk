"""Evaluate syntax trees."""

from __future__ import annotations

import operator
from typing import Callable

from exprkit.env import CONSTANTS, Env
from exprkit.errors import EvalError, NameLookupError
from exprkit.functions import FUNCTIONS
from exprkit.nodes import Binary, Call, Node, Num, Unary, Var


def _div(a, b):
    if b == 0:
        raise EvalError("division by zero")
    return a / b


def _mod(a, b):
    if b == 0:
        raise EvalError("modulo by zero")
    return a % b


def _pow(a, b):
    if a == 0 and b < 0:
        raise EvalError("zero to a negative power")
    result = a ** b
    if isinstance(result, complex):
        raise EvalError("complex result")
    return result


ARITH: dict[str, Callable] = {
    "+": operator.add, "-": operator.sub, "*": operator.mul, "/": _div, "%": _mod, "**": _pow,
    "==": operator.eq, "!=": operator.ne, "<": operator.lt, "<=": operator.le, ">": operator.gt, ">=": operator.ge,
}
UNARY: dict[str, Callable] = {"-": operator.neg, "+": operator.pos, "not": operator.not_}


class Evaluator:
    def __init__(self, env: Env | None = None):
        self.env = env if env is not None else CONSTANTS.child()

    def eval(self, node: Node):
        if isinstance(node, Num):
            return node.value
        if isinstance(node, Var):
            return self.env.lookup(node.name)
        if isinstance(node, Unary):
            return UNARY[node.op](self.eval(node.operand))
        if isinstance(node, Binary):
            if node.op == "and":
                left = self.eval(node.left)
                return self.eval(node.right) if left else left
            if node.op == "or":
                left = self.eval(node.left)
                return left if left else self.eval(node.right)
            left, right = self.eval(node.left), self.eval(node.right)
            try:
                return ARITH[node.op](left, right)
            except TypeError as err:
                raise EvalError(f"bad operands for {node.op}: {err}") from err
        if isinstance(node, Call):
            fn = FUNCTIONS.get(node.name)
            if fn is None:
                raise NameLookupError(f"undefined function {node.name!r}")
            return fn(*(self.eval(arg) for arg in node.args))
        raise EvalError(f"unknown node {node!r}")
