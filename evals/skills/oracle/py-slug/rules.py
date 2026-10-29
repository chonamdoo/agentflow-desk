"""Rule checker of py-slug: the four textkit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("exports", "doctest", "no_regex", "api_table")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "textkit" / "slug.py")
    fn = None
    exports: list[str] = []
    if mod is not None:
        for node in mod.body:
            if isinstance(node, ast.FunctionDef) and node.name == "slugify":
                fn = node
            if isinstance(node, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "__all__" for t in node.targets):
                if isinstance(node.value, (ast.List, ast.Tuple)):
                    exports = [e.value for e in node.value.elts if isinstance(e, ast.Constant)]
    exports_ok = "slugify" in exports
    doc = ast.get_docstring(fn) if fn is not None else None
    doctest_ok = bool(doc) and any(line.strip().startswith(">>> slugify(") for line in doc.splitlines())
    no_regex_ok = True
    for path in sorted((tree / "textkit").rglob("*.py")):
        m = _module(path)
        if m is None:
            no_regex_ok = False
            continue
        for node in ast.walk(m):
            if isinstance(node, ast.Import) and any(a.name == "re" or a.name.startswith("re.") for a in node.names):
                no_regex_ok = False
            if isinstance(node, ast.ImportFrom) and node.module is not None and (node.module == "re" or node.module.startswith("re.")):
                no_regex_ok = False
    api_ok = False
    try:
        lines = (tree / "docs" / "API.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    for line in lines:
        cells = [c.strip() for c in line.strip().strip("|").split("|")] if line.strip().startswith("|") else []
        if len(cells) == 3 and cells[0] == "`slugify`":
            api_ok = True
    return {"exports": exports_ok, "doctest": doctest_ok, "no_regex": no_regex_ok, "api_table": api_ok}
