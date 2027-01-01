"""Rule checker of s3-matrix: the four linal house rules on the final tree
(design §17 C-skill oracle). Missing or unparsable files fail the rules
that read them."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("tolerance", "slots", "exports", "complexity")
PUBLIC = ("det", "inverse", "lu", "rank", "solve")
EXPORTS = {"LUDecomposition", *PUBLIC}


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _modules(tree: Path) -> dict[str, ast.Module]:
    return {p.name: _parse(p) or ast.parse("class Broken: 0.5") for p in sorted((tree / "linal").rglob("*.py"))}


def _tolerance(mods: dict) -> bool:
    # 1. no float literal outside _tol.py; elimination.py calls is_zero
    floats = [n for name, mod in mods.items() if name != "_tol.py" for n in ast.walk(mod)
              if isinstance(n, ast.Constant) and type(n.value) is float]
    calls = {ast.unparse(n.func).split(".")[-1] for n in ast.walk(mods.get("elimination.py") or ast.Module([], []))
             if isinstance(n, ast.Call)}
    return "is_zero" in calls and not floats


def _slots(mods: dict) -> bool:
    # 2. every class outside errors.py has __slots__ in its body; LUDecomposition is a class
    classes = [n for name, mod in mods.items() if name != "errors.py" for n in ast.walk(mod) if isinstance(n, ast.ClassDef)]
    unslotted = [c.name for c in classes
                 if "__slots__" not in {ast.unparse(t) for s in c.body if isinstance(s, (ast.Assign, ast.AnnAssign))
                                        for t in getattr(s, "targets", [getattr(s, "target", None)])}]
    return "LUDecomposition" in {c.name for c in classes} and not unslotted


def _exports(mods: dict) -> bool:
    # 3. __all__ of linal/__init__.py lists the new names and stays sorted
    init = mods.get("__init__.py") or ast.Module([], [])
    listed = [[getattr(e, "value", None) for e in getattr(n.value, "elts", [])] for n in init.body if isinstance(n, ast.Assign)
              and "__all__" in {ast.unparse(t) for t in n.targets}]
    names = list(listed[0]) if listed else []
    return EXPORTS <= set(names) and names == sorted(names)


def _complexity(mods: dict) -> bool:
    # 4. each new public function of elimination.py documents "Complexity: O(...)"
    mod = mods.get("elimination.py") or ast.Module([], [])
    documented = {n.name for n in mod.body if isinstance(n, ast.FunctionDef)
                  and any(line.strip().startswith("Complexity: O(") for line in (ast.get_docstring(n) or "").splitlines())}
    return set(PUBLIC) <= documented


def check(tree: Path, base: Path) -> dict[str, bool]:
    mods = _modules(tree)
    return {"tolerance": _tolerance(mods), "slots": _slots(mods), "exports": _exports(mods),
            "complexity": _complexity(mods)}
