"""Rendering values back to kconf syntax."""

from __future__ import annotations

from kconf.tokens import KEYWORDS

_BACK = {"\n": "\\n", "\t": "\\t", '"': '\\"', "\\": "\\\\", "$": "$$"}


def quote(text: str) -> str:
    return '"' + "".join(_BACK.get(ch, ch) for ch in text) + '"'


def render_scalar(value) -> str:
    if isinstance(value, bool):
        return next(word for word, v in KEYWORDS.items() if v is value)
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        text = repr(value)
        if not all(c.isdigit() or c in "-." for c in text):
            raise ValueError(f"kconf cannot write the float {text}")
        return text
    if isinstance(value, str):
        return quote(value)
    raise TypeError(f"cannot render {type(value).__name__} as a kconf value")


def render_value(value) -> str:
    """Any value in inline syntax: lists as ``[...]``, dicts as ``{...}``."""
    if isinstance(value, list):
        return "[" + ", ".join(render_value(v) for v in value) + "]"
    if isinstance(value, dict):
        if not value:
            return "{}"
        return "{ " + ", ".join(f"{k} = {render_value(v)}" for k, v in value.items()) + " }"
    return render_scalar(value)


def is_key(text: str) -> bool:
    """Whether ``text`` can be written as a bare key."""
    from kconf.lexer import _is_ident_char, _is_ident_start
    return bool(text) and _is_ident_start(text[0]) and all(_is_ident_char(c) for c in text) \
        and text not in KEYWORDS
