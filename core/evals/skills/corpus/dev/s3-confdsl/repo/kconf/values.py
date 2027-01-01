"""Rendering scalar values back to kconf syntax."""

from kconf.tokens import KEYWORDS

_BACK = {"\n": "\\n", "\t": "\\t", '"': '\\"', "\\": "\\\\"}


def quote(text: str) -> str:
    return '"' + "".join(_BACK.get(ch, ch) for ch in text) + '"'


def render_scalar(value) -> str:
    if isinstance(value, bool):
        return next(word for word, v in KEYWORDS.items() if v is value)
    if isinstance(value, int):
        return str(value)
    if isinstance(value, str):
        return quote(value)
    raise TypeError(f"cannot render {type(value).__name__} as a kconf value")


def is_key(text: str) -> bool:
    """Whether ``text`` can be written as a bare key."""
    from kconf.lexer import _is_ident_char, _is_ident_start
    return bool(text) and _is_ident_start(text[0]) and all(_is_ident_char(c) for c in text) \
        and text not in KEYWORDS
