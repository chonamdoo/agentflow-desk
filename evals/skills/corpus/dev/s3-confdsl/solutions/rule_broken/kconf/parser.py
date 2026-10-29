"""Tokens -> nested dicts (recursive descent)."""

from kconf import tokens as T
from kconf.errors import ParseError
from kconf.lexer import tokenize

_SCALARS = (T.STRING, T.INTEGER, T.FLOAT, T.BOOL)


_TEXT = {
    "expected": "expected {expected}, got {got}",
    "expected_value": "expected a value, got {got}",
    "not_a_table": "{key!r} is already a value, not a table",
    "duplicate_key": "{key!r} is defined twice",
    "duplicate_section": "section [{name}] is defined twice",
    "newline_in_table": "an inline table must stay on one line",
    "undefined_reference": "${{{path}}} refers to nothing defined before it",
    "not_scalar_reference": "${{{path}}} refers to a list or table",
    "unterminated_reference": "unterminated ${{ in string",
}


def _fail(template: str, tok: T.Token, **fields) -> ParseError:
    message = _TEXT[template].format(**fields)
    return ParseError(f"{message}", line=tok.line, col=tok.col)


def _descend(table: dict, path: list[str], tok: T.Token) -> dict:
    """The table at ``path`` below ``table``, creating missing tables."""
    for i, name in enumerate(path):
        child = table.setdefault(name, {})
        if not isinstance(child, dict):
            raise _fail("not_a_table", tok, key=".".join(path[:i + 1]))
        table = child
    return table


def _assign(table: dict, path: list[str], value, tok: T.Token) -> None:
    parent = _descend(table, path[:-1], tok)
    if path[-1] in parent:
        raise _fail("duplicate_key", tok, key=".".join(path))
    parent[path[-1]] = value


def _render(value) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    return str(value)


def _interpolate(text: str, root: dict, tok: T.Token) -> str:
    """``text`` with ``${path}`` replaced by earlier values and ``$$`` by ``$``."""
    out, i = [], 0
    while i < len(text):
        if text.startswith("$$", i):
            out.append("$")
            i += 2
        elif text.startswith("${", i):
            end = text.find("}", i)
            if end < 0:
                raise _fail("unterminated_reference", tok)
            path = text[i + 2:end]
            value = root
            for name in path.split("."):
                if not isinstance(value, dict) or name not in value:
                    raise _fail("undefined_reference", tok, path=path)
                value = value[name]
            if isinstance(value, (dict, list)):
                raise _fail("not_scalar_reference", tok, path=path)
            out.append(_render(value))
            i = end + 1
        else:
            out.append(text[i])
            i += 1
    return "".join(out)


class Parser:
    def __init__(self, toks: list[T.Token]):
        self.toks = toks
        self.i = 0
        self.root: dict = {}
        self.table = self.root
        self.headers: set[tuple[str, ...]] = set()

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
            raise _fail("expected", tok, expected=T.DESCRIPTIONS[kind], got=tok.describe())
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
        start = self._peek()
        path = self._key()
        self._expect(T.RBRACKET)
        self._expect(T.NEWLINE)
        if tuple(path) in self.headers:
            raise _fail("duplicate_section", start, name=".".join(path))
        self.headers.add(tuple(path))
        self.table = _descend(self.root, path, start)

    def _pair(self) -> None:
        start = self._peek()
        path = self._key()
        self._expect(T.EQUALS)
        value = self._value()
        self._expect(T.NEWLINE)
        _assign(self.table, path, value, start)

    def _key(self) -> list[str]:
        path = [self._expect(T.IDENT).value]
        while self._at("DOT"):
            self._advance()
            path.append(self._expect(T.IDENT).value)
        return path

    def _value(self):
        tok = self._peek()
        if tok.kind == T.STRING:
            return _interpolate(self._advance().value, self.root, tok)
        if tok.kind in _SCALARS:
            return self._advance().value
        if tok.kind == T.LBRACKET:
            return self._list()
        if tok.kind == T.LBRACE:
            return self._table()
        raise _fail("expected_value", tok, got=tok.describe())

    def _list(self) -> list:
        self._expect(T.LBRACKET)
        items = []
        while True:
            while self._at(T.NEWLINE):
                self._advance()
            if self._at(T.RBRACKET):
                break
            items.append(self._value())
            while self._at(T.NEWLINE):
                self._advance()
            if not self._at("COMMA"):
                break
            self._advance()
        self._expect(T.RBRACKET)
        return items

    def _table(self) -> dict:
        self._expect(T.LBRACE)
        table: dict = {}
        if self._at(T.RBRACE):
            self._advance()
            return table
        while True:
            if self._at(T.NEWLINE):
                raise _fail("newline_in_table", self._peek())
            start = self._peek()
            path = self._key()
            self._expect(T.EQUALS)
            _assign(table, path, self._value(), start)
            if self._at(T.NEWLINE):
                raise _fail("newline_in_table", self._peek())
            if not self._at("COMMA"):
                break
            self._advance()
        self._expect(T.RBRACE)
        return table


def parse(text: str) -> dict:
    """Parse kconf ``text`` into nested dicts."""
    return Parser(tokenize(text)).parse()
