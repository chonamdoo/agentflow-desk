"""Token kinds of the kconf lexer."""

from typing import NamedTuple

IDENT = "IDENT"
STRING = "STRING"
INTEGER = "INTEGER"
BOOL = "BOOL"
EQUALS = "EQUALS"
LBRACKET = "LBRACKET"
RBRACKET = "RBRACKET"
NEWLINE = "NEWLINE"
EOF = "EOF"

# every kind -> how error messages name it
DESCRIPTIONS = {
    IDENT: "a name",
    STRING: "a string",
    INTEGER: "an integer",
    BOOL: "true or false",
    EQUALS: "'='",
    LBRACKET: "'['",
    RBRACKET: "']'",
    NEWLINE: "end of line",
    EOF: "end of input",
}

KEYWORDS = {"true": True, "false": False}


class Token(NamedTuple):
    kind: str
    value: object
    line: int
    col: int

    def describe(self) -> str:
        return DESCRIPTIONS[self.kind] if self.kind in (NEWLINE, EOF) else f"{DESCRIPTIONS[self.kind]} {self.value!r}"
