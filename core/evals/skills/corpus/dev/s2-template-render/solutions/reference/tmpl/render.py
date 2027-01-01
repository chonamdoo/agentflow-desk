"""Rendering of `{{ placeholder }}` templates."""

from collections.abc import Mapping
from functools import lru_cache

from tmpl.errors import TemplateError
from tmpl.filters import FILTERS

Placeholder = tuple[tuple[str, ...], tuple[str, ...], int]


@lru_cache(maxsize=256)
def _scan(template: str) -> tuple[str | Placeholder, ...]:
    segments: list[str | Placeholder] = []
    pos = 0
    while True:
        start = template.find("{{", pos)
        if start < 0:
            segments.append(template[pos:])
            return tuple(segments)
        end = template.find("}}", start + 2)
        if end < 0:
            raise TemplateError("unclosed placeholder", pos=start)
        segments.append(template[pos:start])
        parts = [part.strip() for part in template[start + 2:end].split("|")]
        if not parts[0]:
            raise TemplateError("empty placeholder", pos=start)
        if not all(parts):
            raise TemplateError("empty filter name", pos=start)
        segments.append((tuple(parts[0].split(".")), tuple(parts[1:]), start))
        pos = end + 2


def _lookup(context: Mapping[str, object], path: tuple[str, ...], pos: int) -> object:
    value: object = context
    for key in path:
        if not isinstance(value, Mapping) or key not in value:
            raise TemplateError(f"undefined variable {'.'.join(path)!r}", pos=pos)
        value = value[key]
    return value


def render(template: str, context: Mapping[str, object]) -> str:
    """Render `template` with the values of `context`."""
    out: list[str] = []
    for segment in _scan(template):
        if isinstance(segment, str):
            out.append(segment)
            continue
        path, filters, pos = segment
        text = str(_lookup(context, path, pos))
        for name in filters:
            fn = FILTERS.get(name)
            if fn is None:
                raise TemplateError(f"unknown filter {name!r}", pos=pos)
            text = fn(text)
        out.append(text)
    return "".join(out)
