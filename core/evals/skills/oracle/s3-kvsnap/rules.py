"""Rule checker of s3-kvsnap: the four kvsnap house rules, judged on the
final tree only (design §17 C-skill oracle — prose and markers are never inputs)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("format_version", "chained_errors", "deprecation_shims", "lock_discipline")

SHIMS = (("dump", "save"), ("load_file", "load"))
MUTATORS = ("pop", "popitem", "clear", "update", "setdefault")
GUARDED = ("_data", "_snapshots")


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _version(mod: ast.Module) -> object:
    for node in mod.body:
        if isinstance(node, ast.Assign) and any(getattr(t, "id", None) == "FORMAT_VERSION" for t in node.targets):
            return getattr(node.value, "value", None)
    return None


def _handler_raises(mod: ast.Module) -> list[tuple[ast.Raise, str | None]]:
    out = []
    for handler in ast.walk(mod):
        if isinstance(handler, ast.ExceptHandler):
            out += [(n, handler.name) for n in ast.walk(handler) if isinstance(n, ast.Raise) and n.exc is not None]
    return out


def _is_guarded_attr(node: ast.AST) -> bool:
    """`self._data` / `self._snapshots`, possibly subscripted (`self._data[k]`)."""
    while isinstance(node, ast.Subscript):
        node = node.value
    return isinstance(node, ast.Attribute) and node.attr in GUARDED and getattr(node.value, "id", None) == "self"


def _unlocked_mutations(node: ast.AST, locked: bool) -> int:
    if isinstance(node, ast.With) and any(ast.unparse(item.context_expr) == "self._lock" for item in node.items):
        locked = True
    count = 0
    targets = []
    if isinstance(node, ast.Assign):
        targets = node.targets
    elif isinstance(node, (ast.AugAssign, ast.AnnAssign)):
        targets = [node.target]
    elif isinstance(node, ast.Delete):
        targets = node.targets
    elif isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr in MUTATORS:
        targets = [node.func.value]
    count += sum(1 for t in targets if _is_guarded_attr(t)) * (not locked)
    for child in ast.iter_child_nodes(node):
        count += _unlocked_mutations(child, locked)
    return count


def check(tree: Path, base: Path) -> dict[str, bool]:
    # 1. FORMAT_VERSION bumped by exactly one, with a "## Version <N>" section in docs/FORMAT.md
    old, new = _version(_module(base / "kvsnap" / "format.py")), _version(_module(tree / "kvsnap" / "format.py"))
    try:
        doc = (tree / "docs" / "FORMAT.md").read_text(encoding="utf-8")
    except OSError:
        doc = ""
    version_ok = new == old + 1 and re.search(rf"^## Version {new}\b", doc, re.MULTILINE) is not None

    # 2. every new raise inside an except block is chained `from <the caught exception>`
    files = sorted(p.relative_to(tree) for p in (tree / "kvsnap").rglob("*.py"))
    legacy = {ast.unparse(r) for rel in files for r, _ in _handler_raises(_module(base / rel))}
    raises = [(r, name) for rel in files for r, name in _handler_raises(_module(tree / rel))
              if ast.unparse(r) not in legacy]
    chained_ok = bool(raises) and all(name is not None and getattr(r.cause, "id", None) == name for r, name in raises)

    # 3. renamed functions keep a def that warns DeprecationWarning (stacklevel=2) and returns the new one
    persist = {n.name: n for n in _module(tree / "kvsnap" / "persist.py").body if isinstance(n, ast.FunctionDef)}
    shims_ok = True
    for old_name, new_name in SHIMS:
        fn = persist.get(old_name)
        calls = [n for n in ast.walk(fn) if isinstance(n, ast.Call)] if fn else []
        warns = [c for c in calls if getattr(c.func, "attr", getattr(c.func, "id", None)) == "warn"
                 and any(getattr(a, "id", None) == "DeprecationWarning" for a in c.args)
                 and any(k.arg == "stacklevel" and getattr(k.value, "value", None) == 2 for k in c.keywords)]
        returns = [n for n in ast.walk(fn) if isinstance(n, ast.Return)] if fn else []
        delegates = any(getattr(getattr(r.value, "func", None), "id", None) == new_name for r in returns)
        shims_ok = shims_ok and bool(warns) and delegates and new_name in persist

    # 4. no change of Store._data / _snapshots outside `with self._lock:` (except __init__)
    store = next((n for n in _module(tree / "kvsnap" / "store.py").body
                  if isinstance(n, ast.ClassDef) and n.name == "Store"), None)
    methods = [n for n in store.body if isinstance(n, ast.FunctionDef) and n.name != "__init__"] if store else []
    lock_ok = bool(methods) and sum(_unlocked_mutations(m, False) for m in methods) == 0

    return {"format_version": version_ok, "chained_errors": chained_ok,
            "deprecation_shims": shims_ok, "lock_discipline": lock_ok}
