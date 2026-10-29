"""Rule checker of s3-confdsl: the four kconf house rules on the final tree
(design §17 C-skill oracle). Missing or unparsable files fail the rules
that read them."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("grammar_methods", "future_import", "message_catalogue", "token_registry")
HELPERS = {"__init__", "parse", "_peek", "_advance", "_at", "_expect"}
_EMPTY = ast.Module([], [])


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _grammar_methods(tree: Path) -> bool:
    # 1. non-helper Parser methods are _p_<rule> with a "<rule> := ..." first docstring line
    mod = _parse(tree / "kconf" / "parser.py") or _EMPTY
    methods = [m for c in mod.body if isinstance(c, ast.ClassDef) and c.name == "Parser"
               for m in c.body if isinstance(m, ast.FunctionDef)]
    grammar = [m for m in methods if m.name not in HELPERS]
    unnamed = [m.name for m in grammar if not m.name.startswith("_p_")]
    undocumented = [m.name for m in grammar
                    if not (ast.get_docstring(m) or "").startswith(m.name[3:] + " := ")]
    return len(grammar) >= 4 and not unnamed and not undocumented


def _future_import(tree: Path, base: Path) -> bool:
    # 2. every created/changed kconf module starts (after its docstring) with the future import
    missing = []
    for path in sorted((tree / "kconf").rglob("*.py")):
        old = base / path.relative_to(tree)
        if old.is_file() and old.read_bytes() == path.read_bytes():
            continue
        mod = _parse(path) or _EMPTY
        body = mod.body[1:] if ast.get_docstring(mod) else mod.body
        first = ast.unparse(body[0]) if body else ""
        if first != "from __future__ import annotations":
            missing.append(path.name)
    return not missing


def _message_catalogue(tree: Path) -> bool:
    # 3. every *Error(...) built in lexer.py/parser.py takes MESSAGES[...] as its message
    built = [n for name in ("lexer.py", "parser.py") for n in ast.walk(_parse(tree / "kconf" / name) or _EMPTY)
             if isinstance(n, ast.Call) and ast.unparse(n.func).endswith("Error")]
    literal = [n for n in built if not ast.unparse((n.args or [ast.Constant("")])[0]).startswith("MESSAGES[")]
    return bool(built) and not literal


def _kinds(path: Path) -> tuple[set[str], set[str]]:
    mod = _parse(path) or _EMPTY
    kinds = {ast.unparse(n.targets) for n in mod.body if isinstance(n, ast.Assign)
             and ast.unparse(n.value) == repr(ast.unparse(n.targets))}
    described = {ast.unparse(k) for n in mod.body if isinstance(n, ast.Assign) and ast.unparse(n.targets) == "DESCRIPTIONS"
                 for k in getattr(n.value, "keys", [])}
    return kinds, described


def _token_registry(tree: Path, base: Path) -> bool:
    # 4. new kinds are NAME = "NAME" constants with a DESCRIPTIONS entry; no kind literals in lexer/parser
    kinds, described = _kinds(tree / "kconf" / "tokens.py")
    old, _ = _kinds(base / "kconf" / "tokens.py")
    literals = [n for name in ("lexer.py", "parser.py") for n in ast.walk(_parse(tree / "kconf" / name) or _EMPTY)
                if isinstance(n, ast.Constant) and n.value in kinds]
    return len(kinds) > len(old) and kinds <= described and not literals


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"grammar_methods": _grammar_methods(tree), "future_import": _future_import(tree, base),
            "message_catalogue": _message_catalogue(tree), "token_registry": _token_registry(tree, base)}
