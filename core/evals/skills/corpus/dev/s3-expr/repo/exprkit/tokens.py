"""The lexer: text -> tokens."""

from __future__ import annotations

from dataclasses import dataclass

from exprkit.errors import LexError

NUM, NAME, OP, LPAREN, RPAREN, COMMA, EOF = "NUM", "NAME", "OP", "LPAREN", "RPAREN", "COMMA", "EOF"

KEYWORD_OPS = ("and", "or", "not")
# Longest first, so "**" wins over "*" and "<=" over "<".
SYMBOL_OPS = ("**", "==", "!=", "<=", ">=", "+", "-", "*", "/", "%", "<", ">")
PUNCT = {"(": LPAREN, ")": RPAREN, ",": COMMA}


@dataclass(frozen=True)
class Token:
    kind: str
    text: str
    pos: int

    def is_op(self, text: str) -> bool:
        return self.kind == OP and self.text == text


def _number(text: str, start: int) -> int:
    """End index of the number literal starting at `start`."""
    i = start
    while i < len(text) and text[i].isdigit():
        i += 1
    if i < len(text) and text[i] == ".":
        i += 1
        while i < len(text) and text[i].isdigit():
            i += 1
    if i < len(text) and text[i] in "eE":
        j = i + 1
        if j < len(text) and text[j] in "+-":
            j += 1
        if j < len(text) and text[j].isdigit():
            i = j
            while i < len(text) and text[i].isdigit():
                i += 1
    return i


def tokenize(text: str) -> list[Token]:
    tokens: list[Token] = []
    i = 0
    while i < len(text):
        ch = text[i]
        if ch.isspace():
            i += 1
            continue
        if ch.isdigit() or (ch == "." and i + 1 < len(text) and text[i + 1].isdigit()):
            end = _number(text, i)
            tokens.append(Token(NUM, text[i:end], i))
            i = end
            continue
        if ch.isalpha() or ch == "_":
            end = i
            while end < len(text) and (text[end].isalnum() or text[end] == "_"):
                end += 1
            word = text[i:end]
            tokens.append(Token(OP if word in KEYWORD_OPS else NAME, word, i))
            i = end
            continue
        if ch in PUNCT:
            tokens.append(Token(PUNCT[ch], ch, i))
            i += 1
            continue
        for op in SYMBOL_OPS:
            if text.startswith(op, i):
                tokens.append(Token(OP, op, i))
                i += len(op)
                break
        else:
            raise LexError(i, f"unexpected character {ch!r}")
    tokens.append(Token(EOF, "", len(text)))
    return tokens
