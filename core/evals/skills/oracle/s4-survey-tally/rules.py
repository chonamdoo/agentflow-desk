"""Rule checker of s4-survey-tally: the four surveykit house rules, judged on
the final tree only (design §17 C-skill oracle)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("registry", "exact_ratios", "warnings", "version")
BANNED = ("warnings", "logging")


def _parse(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _name(node) -> str | None:
    return getattr(node, "id", None) or getattr(node, "attr", None)


def _targets(node) -> list[str]:
    return [ast.unparse(t) for t in getattr(node, "targets", [])]


def _registry(pkg: Path) -> bool:
    renderers = [n.name for n in _parse(pkg / "report.py").body
                 if isinstance(n, ast.FunctionDef) and n.name.startswith("render_")]
    entries = {}
    for node in _parse(pkg / "registry.py").body:
        if _targets(node) == ["REPORTS"]:
            pairs = zip(getattr(node.value, "keys", []), getattr(node.value, "values", []))
            entries = {getattr(k, "value", None): _name(v) for k, v in pairs}
    return all(entries.get(name.removeprefix("render_")) == name for name in renderers)


def _exact_ratios(pkg: Path) -> bool:
    nodes = [n for name in ("tabulate.py", "report.py") for n in ast.walk(_parse(pkg / name))]
    divisions = [n for n in nodes if isinstance(n, (ast.BinOp, ast.AugAssign)) and isinstance(n.op, (ast.Div, ast.FloorDiv))]
    fractions = [n for n in nodes if _name(n) == "Fraction"]
    return not divisions and not fractions


def _nodes(pkg: Path) -> list:
    return [n for path in sorted(pkg.rglob("*.py")) if path.name != "log.py" for n in ast.walk(_parse(path))]


def _helper_calls(pkg: Path) -> int:
    return sum(isinstance(n, ast.Call) and _name(n.func) == "warn_once" for n in _nodes(pkg))


def _warnings(pkg: Path, base: Path) -> bool:
    helper = _helper_calls(pkg) > _helper_calls(base)  # the new skip paths warn through the helper
    bad = [n for n in _nodes(pkg)
           if isinstance(n, ast.Call) and _name(n.func) == "print"
           or isinstance(n, ast.Import) and any(a.name.split(".")[0] in BANNED for a in n.names)
           or isinstance(n, ast.ImportFrom) and str(n.module).split(".")[0] in BANNED]
    return helper and not bad


def _version(pkg: Path) -> bool:
    values = [getattr(n.value, "value", None) for n in _parse(pkg / "__init__.py").body if _targets(n) == ["__version__"]]
    return values == ["0.5.0"]


def check(tree: Path, base: Path) -> dict[str, bool]:
    pkg = tree / "surveykit"
    return {"registry": _registry(pkg), "exact_ratios": _exact_ratios(pkg),
            "warnings": _warnings(pkg, base / "surveykit"), "version": _version(pkg)}
