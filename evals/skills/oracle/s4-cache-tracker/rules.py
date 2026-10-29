"""Rule checker of s4-cache-tracker: the three buildcache house rules,
judged on the final tree only (design §17 C-skill oracle)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("one_traversal", "path_vocabulary", "upstream_files")
BANNED = ("os", "posixpath", "ntpath", "pathlib")
UPSTREAM = ("graph.py", "paths.py")


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _name(node) -> str | None:
    return getattr(node, "id", None) or getattr(node, "attr", None)


def _modules(root: Path) -> list[tuple[str, ast.Module]]:
    pkg = root / "buildcache"
    return [(str(p.relative_to(pkg)), _parse(p)) for p in sorted(pkg.rglob("*.py"))]


def _one_traversal(tree: Path) -> bool:
    nodes = [n for name, m in _modules(tree) if name != "graph.py" for n in ast.walk(m)]
    loops = [n for n in nodes if isinstance(n, ast.While)]
    functions = [n for n in nodes if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]
    recursive = [f for f in functions for c in ast.walk(f)
                 if isinstance(c, ast.Call) and isinstance(c.func, ast.Name) and c.func.id == f.name]
    walks = [c for c in ast.walk(_parse(tree / "buildcache" / "invalidate.py"))
             if isinstance(c, ast.Call) and _name(c.func) == "walk"]
    return bool(walks) and not loops and not recursive


def _path_vocabulary(tree: Path) -> bool:
    bad = [n for name, m in _modules(tree) if name not in ("paths.py", "cli.py") for n in ast.walk(m)
           if isinstance(n, ast.Import) and any(a.name.split(".")[0] in BANNED for a in n.names)
           or isinstance(n, ast.ImportFrom) and str(n.module).split(".")[0] in BANNED]
    return not bad


def _bytes(path: Path) -> bytes | None:
    try:
        return path.read_bytes()
    except OSError:
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    upstream = all(_bytes(tree / "buildcache" / f) == _bytes(base / "buildcache" / f) for f in UPSTREAM)
    return {"one_traversal": _one_traversal(tree), "path_vocabulary": _path_vocabulary(tree),
            "upstream_files": upstream}
