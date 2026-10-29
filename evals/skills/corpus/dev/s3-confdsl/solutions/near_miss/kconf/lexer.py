"""Text -> tokens."""

from __future__ import annotations

from kconf import tokens as T
from kconf.errors import LexError
from kconf.messages import MESSAGES

_ESCAPES = {"n": "\n", "t": "\t", '"': '"', "\\": "\\"}
_SINGLE = {"=": T.EQUALS, "[": T.LBRACKET, "]": T.RBRACKET, "{": T.LBRACE, "}": T.RBRACE,
           ",": "COMMA", ".": T.DOT}


def _is_ident_start(ch: str) -> bool:
    return ch.isascii() and (ch.isalpha() or ch == "_")


def _is_ident_char(ch: str) -> bool:
    return len(ch) == 1 and ch.isascii() and (ch.isalnum() or ch in "_-")


class Lexer:
    def __init__(self, text: str):
        self.text = text
        self.pos = 0
        self.line = 1
        self.col = 1
        self.out: list[T.Token] = []

    def _peek(self, offset: int = 0) -> str:
        i = self.pos + offset
        return self.text[i] if i < len(self.text) else ""

    def _advance(self) -> str:
        ch = self.text[self.pos]
        self.pos += 1
        if ch == "\n":
            self.line += 1
            self.col = 1
        else:
            self.col += 1
        return ch

    def _emit(self, kind: str, value, line: int, col: int) -> None:
        self.out.append(T.Token(kind, value, line, col))

    def run(self) -> list[T.Token]:
        while self.pos < len(self.text):
            ch = self._peek()
            line, col = self.line, self.col
            if ch == "\n":
                self._advance()
                if self.out and self.out[-1].kind != T.NEWLINE:
                    self._emit(T.NEWLINE, None, line, col)
            elif ch in " \t\r":
                self._advance()
            elif ch == "#":
                while self._peek() not in ("", "\n"):
                    self._advance()
            elif ch.isdigit() or (ch in "+-" and self._peek(1).isdigit()):
                self._number(line, col)
            elif ch in _SINGLE:
                self._advance()
                self._emit(_SINGLE[ch], ch, line, col)
            elif ch == '"':
                self._string(line, col)
            elif _is_ident_start(ch):
                self._word(line, col)
            else:
                raise LexError(MESSAGES["unexpected_char"].format(char=ch), line=line, col=col)
        if self.out and self.out[-1].kind != T.NEWLINE:
            self._emit(T.NEWLINE, None, self.line, self.col)
        self._emit(T.EOF, None, self.line, self.col)
        return self.out

    def _string(self, line: int, col: int) -> None:
        self._advance()
        chars = []
        while True:
            ch = self._peek()
            if ch == "":
                raise LexError(MESSAGES["unterminated_string"], line=line, col=col)
            if ch == "\n":
                raise LexError(MESSAGES["newline_in_string"], line=self.line, col=self.col)
            self._advance()
            if ch == '"':
                break
            if ch == "\\":
                esc = self._peek()
                if esc not in _ESCAPES:
                    raise LexError(MESSAGES["bad_escape"].format(char=esc), line=self.line, col=self.col)
                self._advance()
                chars.append(_ESCAPES[esc])
            else:
                chars.append(ch)
        self._emit(T.STRING, "".join(chars), line, col)

    def _digits(self) -> str:
        """Digits with single underscores between them; '' when there are none."""
        out = []
        while self._peek().isdigit():
            out.append(self._advance())
            if self._peek() == "_" and self._peek(1).isdigit():
                self._advance()
        return "".join(out)

    def _number(self, line: int, col: int) -> None:
        start = self.pos
        sign = self._advance() if self._peek() in "+-" else ""
        whole = self._digits()
        fraction = None
        if self._peek() == ".":
            self._advance()
            fraction = self._digits()
        tail = self._peek()
        if fraction == "" or _is_ident_char(tail) or tail == ".":
            text = self.text[start:self.pos] + tail
            raise LexError(MESSAGES["bad_number"].format(text=text), line=line, col=col)
        if fraction is None:
            self._emit(T.INTEGER, int(sign + whole), line, col)
        else:
            self._emit(T.FLOAT, float(f"{sign}{whole}.{fraction}"), line, col)

    def _word(self, line: int, col: int) -> None:
        start = self.pos
        while _is_ident_char(self._peek()):
            self._advance()
        word = self.text[start:self.pos]
        if word in T.KEYWORDS:
            self._emit(T.BOOL, T.KEYWORDS[word], line, col)
        else:
            self._emit(T.IDENT, word, line, col)


def tokenize(text: str) -> list[T.Token]:
    """The tokens of ``text``, ending with NEWLINE (if any tokens) and EOF."""
    return Lexer(text).run()
