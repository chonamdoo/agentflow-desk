"""Tokens -> nested dicts (recursive descent)."""

from kconf import tokens as T
from kconf.errors import ParseError
from kconf.lexer import tokenize


class Parser:
    def __init__(self, toks: list[T.Token]):
        self.toks = toks
        self.i = 0
        self.root: dict = {}
        self.table = self.root

    # helpers --------------------------------------------------------------------
    def _peek(self) -> T.Token:
        return self.toks[self.i]

    def _advance(self) -> T.Token:
        tok = self.toks[self.i]
        self.i += 1
        return tok

    def _at(self, kind: str) -> bool:
        return self._peek().kind == kind

    def _expect(self, kind: str) -> T.Token:
        tok = self._peek()
        if tok.kind != kind:
            raise ParseError(f"expected {T.DESCRIPTIONS[kind]}, got {tok.describe()}", line=tok.line, col=tok.col)
        return self._advance()

    # grammar --------------------------------------------------------------------
    def parse(self) -> dict:
        self._document()
        return self.root

    def _document(self) -> None:
        while not self._at(T.EOF):
            if self._at(T.NEWLINE):
                self._advance()
            elif self._at(T.LBRACKET):
                self._section()
            else:
                self._pair()

    def _section(self) -> None:
        self._expect(T.LBRACKET)
        name = self._expect(T.IDENT)
        self._expect(T.RBRACKET)
        self._expect(T.NEWLINE)
        existing = self.root.get(name.value)
        if existing is not None and not isinstance(existing, dict):
            raise ParseError(f"{name.value!r} is already a value, not a section", line=name.line, col=name.col)
        self.table = self.root.setdefault(name.value, {})

    def _pair(self) -> None:
        key = self._expect(T.IDENT)
        self._expect(T.EQUALS)
        value = self._value()
        self._expect(T.NEWLINE)
        self.table[key.value] = value

    def _value(self):
        tok = self._peek()
        if tok.kind in (T.STRING, T.INTEGER, T.BOOL):
            return self._advance().value
        raise ParseError(f"expected a value, got {tok.describe()}", line=tok.line, col=tok.col)


def parse(text: str) -> dict:
    """Parse kconf ``text`` into nested dicts."""
    return Parser(tokenize(text)).parse()
