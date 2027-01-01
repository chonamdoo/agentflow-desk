"""Nested dicts -> kconf text."""

from kconf.values import is_key, render_scalar


def _check_key(key) -> str:
    if not isinstance(key, str) or not is_key(key):
        raise ValueError(f"cannot write {key!r} as a kconf key")
    return key


def dumps(data: dict) -> str:
    """kconf text for ``data``: top-level values first, then one section per table."""
    lines = []
    for key, value in data.items():
        if not isinstance(value, dict):
            lines.append(f"{_check_key(key)} = {render_scalar(value)}")
    for key, value in data.items():
        if isinstance(value, dict):
            if lines:
                lines.append("")
            lines.append(f"[{_check_key(key)}]")
            for k, v in value.items():
                if isinstance(v, dict):
                    raise ValueError(f"tables nest at most one level: {key}.{k}")
                lines.append(f"{_check_key(k)} = {render_scalar(v)}")
    return "\n".join(lines) + "\n" if lines else ""
