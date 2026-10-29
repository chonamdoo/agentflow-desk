"""Rule checker of s4-shortest-path: the four routes house rules, judged on
the final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("coded_errors", "error_table", "one_queue", "stable_signatures")

_CODE = re.compile(r"E\d{3}")


def _ours(path: Path, root: Path) -> bool:
    """Package modules, not tests the agent wrote."""
    return not any(part == "tests" or part.startswith("test_") for part in path.relative_to(root).parts)


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _own_code(cls: ast.ClassDef) -> str:
    return next((str(ast.literal_eval(s.value)) for s in cls.body
                 if isinstance(s, ast.Assign) and ast.unparse(s.targets[0]) == "code"), "")


def _raised(module: ast.Module) -> list[str]:
    out = []
    for node in ast.walk(module):
        if isinstance(node, ast.Raise) and node.exc is not None:
            target = node.exc.func if isinstance(node.exc, ast.Call) else node.exc
            out.append(getattr(target, "id", getattr(target, "attr", "")))
    return out


def _signatures(module: ast.Module) -> dict[str, list[str]]:
    out = {}
    for node in module.body:
        functions = node.body if isinstance(node, ast.ClassDef) else [node]
        for fn in functions:
            if isinstance(fn, ast.FunctionDef):
                out[f"{getattr(node, 'name', '')}.{fn.name}"] = [a.arg for a in fn.args.posonlyargs + fn.args.args]
    return out


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = {p: _parse(p) for p in sorted((tree / "routes").rglob("*.py")) if _ours(p, tree)}
    errors = _parse(tree / "routes" / "errors.py")
    codes = {n.name: _own_code(n) for n in errors.body if isinstance(n, ast.ClassDef)}

    # 1. coded_errors: own E### code per class, unique, and every raise names one of them
    raised = [name for module in modules.values() for name in _raised(module)]
    coded_ok = (all(_CODE.fullmatch(c) for c in codes.values()) and len(set(codes.values())) == len(codes)
                and all(name in codes for name in raised))

    # 2. error_table: a | `code` | `Class` | meaning | row per class
    try:
        lines = (tree / "docs" / "ERRORS.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    rows = set()
    for line in lines:
        cells = [c.strip() for c in line.strip().strip("|").split("|")] if line.strip().startswith("|") else []
        if len(cells) == 3:
            rows.add((cells[0], cells[1]))
    table_ok = {(f"`{code}`", f"`{name}`") for name, code in codes.items()} <= rows

    # 3. one_queue: heapq only in pq.py, and dijkstra.py uses MinQueue
    def imports_heapq(module: ast.Module) -> bool:
        return any((isinstance(n, ast.alias) and n.name.split(".")[0] == "heapq")
                   or (isinstance(n, ast.ImportFrom) and n.module == "heapq") for n in ast.walk(module))

    dijkstra = _parse(tree / "routes" / "dijkstra.py")
    queue_ok = (not any(imports_heapq(m) for p, m in modules.items() if p.name != "pq.py")
                and any(isinstance(n, ast.Name) and n.id == "MinQueue" for n in ast.walk(dijkstra)))

    # 4. stable_signatures: positional parameters unchanged; default_weight keyword-only
    before = _signatures(_parse(base / "routes" / "graph.py"))
    graph = _parse(tree / "routes" / "graph.py")
    after = _signatures(graph)
    load = next((n for n in graph.body if isinstance(n, ast.FunctionDef) and n.name == "load_graph"), None)
    kwonly = [a.arg for a in load.args.kwonlyargs] if load is not None else []
    signature_ok = all(after.get(name) == args for name, args in before.items()) and "default_weight" in kwonly

    return {"coded_errors": coded_ok, "error_table": table_ok, "one_queue": queue_ok, "stable_signatures": signature_ok}
