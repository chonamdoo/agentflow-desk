"""Rule checker of s1-ini-config: the three inikit house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("kwonly", "options_doc", "example_file")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _lines(path: Path) -> list[str]:
    try:
        return path.read_text(encoding="utf-8").splitlines()
    except (OSError, UnicodeDecodeError):
        return []


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "inikit" / "parser.py")
    fn = None
    if mod is not None:
        fn = next((n for n in mod.body if isinstance(n, ast.FunctionDef) and n.name == "parse_ini"), None)

    # 1. kwonly: lowercase_keys is a keyword-only parameter
    kwonly_ok = fn is not None and any(a.arg == "lowercase_keys" for a in fn.args.kwonlyargs)

    # 2. options_doc: the exact bullet inside "## Options"
    in_options = False
    doc_ok = False
    for line in _lines(tree / "README.md"):
        if line.startswith("## "):
            in_options = line.strip() == "## Options"
        elif in_options and line.startswith("- `lowercase_keys` (default: `False`):"):
            doc_ok = True

    # 3. example_file: base examples byte-identical, a new example with a continuation line
    known = {p.name: p.read_bytes() for p in sorted((base / "examples").glob("*.ini"))}
    found = {p.name: p.read_bytes() for p in sorted((tree / "examples").glob("*.ini"))}
    unchanged = all(found.get(name) == data for name, data in known.items())
    new = [data.decode("utf-8", "replace") for name, data in found.items() if name not in known]
    continued = any(line[:1] in (" ", "\t") and line.strip() for text in new for line in text.splitlines())
    example_ok = unchanged and continued

    return {"kwonly": kwonly_ok, "options_doc": doc_ok, "example_file": example_ok}
