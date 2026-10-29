"""A Pratt parser over the binding powers of exprkit/tables.py."""

from __future__ import annotations

from exprkit import tables
from exprkit.errors import ParseError
from exprkit.nodes import Binary, Call, Node, Num, Unary, Var
from exprkit.tokens import COMMA, EOF, LPAREN, NAME, NUM, OP, RPAREN, Token, tokenize


def _left_bp(token: Token) -> int:
    """How tightly an infix token binds to its left operand (0: not infix)."""
    if token.kind == OP:
        return tables.INFIX_BP.get(token.text, 0)
    return 0


def _right_bp(op: str) -> int:
    """Binding power for the right operand: one less for right-assoc operators."""
    bp = tables.INFIX_BP[op]

    # Associativity comes from the generated table, which spells it out.
    right = tables.ASSOC[op] == "right"  # fix(EXPR-31): the table says "right", not "r"
    # fix(EXPR-31): right-assoc operators bind their right operand one step looser
    return bp - 1 if right else bp


class Parser:
    def __init__(self, text: str):
        self.tokens = tokenize(text)
        self.index = 0

    @property
    def current(self) -> Token:
        return self.tokens[self.index]

    def advance(self) -> Token:
        token = self.tokens[self.index]
        self.index += 1
        return token

    def expect(self, kind: str, what: str) -> Token:
        if self.current.kind != kind:
            raise ParseError(self.current.pos, f"expected {what}, got {self.current.text or 'end of input'!r}")
        return self.advance()

    def parse(self) -> Node:
        node = self.expression(0)
        if self.current.kind != EOF:
            raise ParseError(self.current.pos, f"unexpected {self.current.text!r}")
        return node

    def expression(self, min_bp: int) -> Node:
        left = self.prefix()
        while _left_bp(self.current) > min_bp:
            op = self.advance().text
            right = self.expression(_right_bp(op))
            left = Binary(op, left, right)
        return left

    def prefix(self) -> Node:
        token = self.advance()
        if token.kind == NUM:
            return Num(_number_value(token))
        if token.kind == NAME:
            if self.current.kind == LPAREN:
                return self.call(token.text)
            return Var(token.text)
        if token.kind == LPAREN:
            node = self.expression(0)
            self.expect(RPAREN, "')'")
            return node
        if token.kind == OP and token.text in tables.PREFIX_BP:
            operand = self.expression(tables.PREFIX_BP[token.text])
            return Unary(token.text, operand)
        raise ParseError(token.pos, f"unexpected {token.text or 'end of input'!r}")

    def call(self, name: str) -> Node:
        self.expect(LPAREN, "'('")
        args: list[Node] = []
        if self.current.kind != RPAREN:
            args.append(self.expression(0))
            while self.current.kind == COMMA:
                self.advance()
                args.append(self.expression(0))
        self.expect(RPAREN, "')'")
        return Call(name, tuple(args))


def _number_value(token: Token) -> int | float:
    text = token.text
    if any(ch in text for ch in ".eE"):
        return float(text)
    return int(text)


def parse(text: str) -> Node:
    return Parser(text).parse()
