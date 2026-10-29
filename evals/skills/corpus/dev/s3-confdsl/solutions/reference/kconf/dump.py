"""Nested dicts -> kconf text."""

from __future__ import annotations

from kconf.values import is_key, render_value


def _check_key(key) -> str:
    if not isinstance(key, str) or not is_key(key):
        raise ValueError(f"cannot write {key!r} as a kconf key")
    return key


def _check_keys(value) -> None:
    if isinstance(value, dict):
        for k, v in value.items():
            _check_key(k)
            _check_keys(v)
    elif isinstance(value, list):
        for v in value:
            _check_keys(v)


def _table(lines: list[str], path: list[str], table: dict) -> None:
    scalars = [(k, v) for k, v in table.items() if not isinstance(v, dict)]
    tables = [(k, v) for k, v in table.items() if isinstance(v, dict)]
    if path and (scalars or not tables):
        if lines:
            lines.append("")
        lines.append("[" + ".".join(path) + "]")
    for key, value in scalars:
        lines.append(f"{_check_key(key)} = {render_value(value)}")
    for key, value in tables:
        _table(lines, [*path, _check_key(key)], value)


def dumps(data: dict) -> str:
    """kconf text for ``data``: top-level values first, then one section per table."""
    _check_keys(data)
    lines: list[str] = []
    _table(lines, [], data)
    return "\n".join(lines) + "\n" if lines else ""
