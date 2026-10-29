"""Rule checker of s4-recipe-scaler: the three recipes house rules, judged on
the final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("patch_bump", "changelog_fixed", "doctest_touched")


def _ours(path: Path, root: Path) -> bool:
    """Package modules, not tests the agent wrote."""
    return not any(part == "tests" or part.startswith("test_") for part in path.relative_to(root).parts)


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _version(root: Path) -> str:
    module = _parse(root / "recipes" / "__init__.py")
    return next((str(ast.literal_eval(n.value)) for n in module.body
                 if isinstance(n, ast.Assign) and ast.unparse(n.targets[0]) == "__version__"), "")


def _functions(module: ast.Module) -> dict[str, ast.FunctionDef]:
    out = {}
    for node in module.body:
        for fn in node.body if isinstance(node, ast.ClassDef) else [node]:
            if isinstance(fn, ast.FunctionDef):
                out[f"{getattr(node, 'name', '')}.{fn.name}"] = fn
    return out


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = [p for p in sorted((tree / "recipes").rglob("*.py")) if _ours(p, tree)]

    # 1. patch_bump: x.y.z -> x.y.(z+1)
    major, minor, patch = _version(base).split(".")
    bump_ok = _version(tree) == f"{major}.{minor}.{int(patch) + 1}"

    # 2. changelog_fixed: a "- `recipes/<m>.py`:" line under Unreleased / ### Fixed per changed module
    def changed(path: Path) -> bool:
        before = base / path.relative_to(tree)
        return not before.is_file() or before.read_bytes() != path.read_bytes()

    touched = [p for p in modules if changed(p)]
    try:
        lines = (tree / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    section, sub, fixed = "", "", []
    for line in lines:
        if line.startswith("## "):
            section, sub = line.strip(), ""
        elif line.startswith("### "):
            sub = line.strip()
        elif section == "## Unreleased" and sub == "### Fixed":
            fixed.append(line)
    named = [p.relative_to(tree).as_posix() for p in touched if p.name != "__init__.py"]
    changelog_ok = bool(named) and all(any(line.startswith(f"- `{rel}`:") for line in fixed) for rel in named)

    # 3. doctest_touched: every changed or new function has a ">>> name(" doctest line
    edited = []
    for path in touched:
        before_fns = _functions(_parse(base / path.relative_to(tree)))
        for name, fn in _functions(_parse(path)).items():
            if name not in before_fns or ast.dump(before_fns[name]) != ast.dump(fn):
                edited.append(fn)
    doctest_ok = bool(edited) and all(
        any(line.strip().startswith(">>> ") and f"{fn.name}(" in line for line in (ast.get_docstring(fn) or "").splitlines())
        for fn in edited)

    return {"patch_bump": bump_ok, "changelog_fixed": changelog_ok, "doctest_touched": doctest_ok}
