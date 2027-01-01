"""Rule checker of s4-permissions: the four acl house rules, judged on the
final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("deprecation_shim", "grammar_doc", "error_codes", "audited")

_MESSAGE = re.compile(r"f?['\"]ACL-(\d{3}): ")
_DIRECTIVES = {"role", "allow", "deny", "user"}


def _ours(path: Path, root: Path) -> bool:
    """Package modules, not tests the agent wrote."""
    return not any(part == "tests" or part.startswith("test_") for part in path.relative_to(root).parts)


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _name(node: ast.AST) -> str:
    return getattr(node, "id", getattr(node, "attr", ""))


def _methods(module: ast.Module, cls: str) -> dict[str, ast.FunctionDef]:
    return {fn.name: fn for node in module.body if isinstance(node, ast.ClassDef) and node.name == cls
            for fn in node.body if isinstance(fn, ast.FunctionDef)}


def _code(exc: ast.AST) -> str:
    args = getattr(exc, "args", [])
    match = _MESSAGE.match(ast.unparse(args[0])) if args else None
    return match.group(1) if match else ""


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = [_parse(p) for p in sorted((tree / "acl").rglob("*.py")) if _ours(p, tree)]

    # 1. deprecation_shim: Policy.add_rule warns DeprecationWarning and delegates to allow
    shim = _methods(_parse(tree / "acl" / "policy.py"), "Policy").get("add_rule")
    calls = [n for n in ast.walk(shim) if isinstance(n, ast.Call)] if shim is not None else []
    warns = any(_name(c.func) == "warn" and any(_name(a) == "DeprecationWarning" for a in c.args) for c in calls)
    shim_ok = warns and any(_name(c.func) == "allow" for c in calls)

    # 2. grammar_doc: "- `<directive> ..." bullets under ## Directives
    try:
        lines = (tree / "docs" / "POLICY.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    section, listed = "", set()
    for line in lines:
        if line.startswith("## "):
            section = line.strip()
        elif section == "## Directives" and line.startswith("- `"):
            listed.add(line[3:].split()[0].strip("`"))
    doc_ok = _DIRECTIVES <= listed

    # 3. error_codes: every raise carries an ACL-nnn: message, each code once
    codes = [_code(n.exc) for m in modules for n in ast.walk(m) if isinstance(n, ast.Raise) and n.exc is not None]
    codes_ok = bool(codes) and all(codes) and len(set(codes)) == len(codes)

    # 4. audited: every new public Checker method calls self._audit itself
    before = _methods(_parse(base / "acl" / "checker.py"), "Checker")
    after = _methods(_parse(tree / "acl" / "checker.py"), "Checker")
    new = [fn for name, fn in after.items() if name not in before and not name.startswith("_")]
    audit_ok = bool(new) and all(
        any(isinstance(c, ast.Call) and ast.unparse(c.func) == "self._audit" for c in ast.walk(fn)) for fn in new)

    return {"deprecation_shim": shim_ok, "grammar_doc": doc_ok, "error_codes": codes_ok, "audited": audit_ok}
