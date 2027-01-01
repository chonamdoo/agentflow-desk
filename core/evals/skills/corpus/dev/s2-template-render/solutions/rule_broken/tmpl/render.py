"""Rendering of `{{ placeholder }}` templates."""

from collections.abc import Mapping

from tmpl.filters import FILTERS

_CACHE: dict = {}


def _scan(template):
    if template in _CACHE:
        return _CACHE[template]
    segments = []
    pos = 0
    while True:
        start = template.find("{{", pos)
        if start < 0:
            segments.append(template[pos:])
            break
        end = template.find("}}", start + 2)
        if end < 0:
            raise ValueError(f"unclosed placeholder at {start}")
        segments.append(template[pos:start])
        parts = [part.strip() for part in template[start + 2:end].split("|")]
        if not all(parts):
            raise ValueError(f"empty placeholder or filter at {start}")
        segments.append((parts[0].split("."), parts[1:], start))
        pos = end + 2
    _CACHE[template] = segments
    return segments


def _apply(name: str, text: str, pos: int) -> str:
    if name == "upper":
        return text.upper()
    if name == "lower":
        return text.lower()
    if name == "title":
        return text.title()
    if name in FILTERS:
        return FILTERS[name](text)
    raise ValueError(f"unknown filter {name!r} at {pos}")


def render(template: str, context: Mapping[str, object]) -> str:
    """Render `template` with the values of `context`."""
    out = []
    for segment in _scan(template):
        if isinstance(segment, str):
            out.append(segment)
            continue
        path, filters, pos = segment
        value = context
        for key in path:
            if not isinstance(value, Mapping) or key not in value:
                raise ValueError(f"undefined variable {'.'.join(path)!r} at {pos}")
            value = value[key]
        text = str(value)
        for name in filters:
            text = _apply(name, text, pos)
        out.append(text)
    return "".join(out)
