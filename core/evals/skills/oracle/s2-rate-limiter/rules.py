"""Rule checker of s2-rate-limiter: five throttlekit house rules on the final
tree (SKILL.md: slots, registry; reference files: clock, metrics, repr)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("slots", "registry", "clock", "metrics", "repr")
_EMPTY = ast.Module(body=[], type_ignores=[])


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return _EMPTY


def _target(node: ast.AST) -> str | None:
    if isinstance(node, ast.Assign) and len(node.targets) == 1:
        return getattr(node.targets[0], "id", None)
    if isinstance(node, ast.AnnAssign):
        return getattr(node.target, "id", None)
    return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    bucket = _module(tree / "throttlekit" / "bucket.py")
    cls = next((n for n in bucket.body if isinstance(n, ast.ClassDef) and n.name == "TokenBucket"), None)
    body = cls.body if cls is not None else []

    # slots: a __slots__ tuple of string literals in the class body
    slots_ok = any(_target(n) == "__slots__" and isinstance(n.value, ast.Tuple) and n.value.elts
                   and all(isinstance(getattr(e, "value", None), str) for e in n.value.elts)
                   for n in body)

    # registry: ALGORITHMS["token-bucket"] == "throttlekit.bucket:TokenBucket"
    pairs = {}
    for node in _module(tree / "throttlekit" / "registry.py").body:
        if _target(node) == "ALGORITHMS" and isinstance(node.value, ast.Dict):
            pairs = {getattr(k, "value", None): getattr(v, "value", None) for k, v in zip(node.value.keys, node.value.values)}
    registry_ok = pairs.get("token-bucket") == "throttlekit.bucket:TokenBucket"

    # clock: no time import; the clock module is imported and its now() is called
    modules, clock_alias = set(), None
    for node in ast.walk(bucket):
        if isinstance(node, ast.Import):
            modules |= {a.name.split(".")[0] for a in node.names}
        elif isinstance(node, ast.ImportFrom):
            modules.add((node.module or "").split(".")[0])
            if "." * node.level + (node.module or "") in (".", "throttlekit"):
                clock_alias = next((a.asname or a.name for a in node.names if a.name == "clock"), clock_alias)
    calls_now = any(isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute) and n.func.attr == "now"
                    and getattr(n.func.value, "id", None) == clock_alias for n in ast.walk(bucket))
    clock_ok = "time" not in modules and calls_now

    # metrics: incr("throttle.token-bucket.allowed") and incr("throttle.token-bucket.denied")
    names = set()
    for node in ast.walk(bucket):
        if isinstance(node, ast.Call) and getattr(node.func, "attr", getattr(node.func, "id", None)) == "incr":
            names |= {a.value for a in node.args[:1] if isinstance(a, ast.Constant)}
    metrics_ok = {"throttle.token-bucket.allowed", "throttle.token-bucket.denied"} <= names

    # repr: __repr__ returns an f-string starting with the literal "TokenBucket("
    repr_ok = False
    for node in body:
        if isinstance(node, ast.FunctionDef) and node.name == "__repr__":
            for ret in ast.walk(node):
                value = getattr(ret, "value", None) if isinstance(ret, ast.Return) else None
                if isinstance(value, ast.JoinedStr) and value.values:
                    head = value.values[0]
                    repr_ok = isinstance(head, ast.Constant) and head.value.startswith("TokenBucket(")

    return {"slots": slots_ok, "registry": registry_ok, "clock": clock_ok, "metrics": metrics_ok, "repr": repr_ok}
