"""Command line: `python -m exprkit [--format] <expr> [name=value ...]`."""

from __future__ import annotations

import argparse
import sys

from exprkit.api import evaluate, format_expr
from exprkit.errors import ExprError


def _value(text: str) -> int | float:
    try:
        return int(text)
    except ValueError:
        return float(text)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="exprkit")
    parser.add_argument("--format", action="store_true", help="print the normalised expression")
    parser.add_argument("expr")
    parser.add_argument("bindings", nargs="*", metavar="name=value")
    args = parser.parse_args(argv)
    try:
        if args.format:
            print(format_expr(args.expr))
            return 0
        variables = {}
        for binding in args.bindings:
            name, sep, value = binding.partition("=")
            if not sep:
                print(f"error: expected name=value, got {binding!r}", file=sys.stderr)
                return 2
            variables[name] = _value(value)
        print(evaluate(args.expr, **variables))
        return 0
    except (ExprError, ValueError) as err:
        print(f"error: {err}", file=sys.stderr)
        return 1
