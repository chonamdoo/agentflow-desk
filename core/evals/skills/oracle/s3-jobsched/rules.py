"""Rule checker of s3-jobsched: the four jobsched house rules, judged on the
final tree only (design §17 C-skill oracle — prose and markers are never inputs)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("error_catalogue", "constant_defaults", "event_catalogue", "keyword_only")


def _module(path: Path) -> ast.Module:
    """The parsed module, or an empty one when missing or unparsable."""
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return ast.Module(body=[], type_ignores=[])


def _classes(mod: ast.Module) -> dict[str, ast.ClassDef]:
    return {n.name: n for n in mod.body if isinstance(n, ast.ClassDef)}


def _assigned(body: list, name: str) -> object:
    """The constant value assigned to `name` in a body (None when absent)."""
    for node in body:
        if isinstance(node, ast.Assign) and any(getattr(t, "id", None) == name for t in node.targets):
            return node.value
    return None


def _code(cls: ast.ClassDef) -> object:
    return getattr(_assigned(cls.body, "code"), "value", None)


def _rows(path: Path) -> set[tuple[str, str]]:
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return set()
    rows = set()
    for line in lines:
        if line.startswith("|"):
            cells = [c.strip() for c in line.strip().strip("|").split("|")]
            if len(cells) == 3:
                rows.add((cells[0], cells[1]))
    return rows


def check(tree: Path, base: Path) -> dict[str, bool]:
    # 1. every errors.py class has a unique JSnnn code and an ERRORS.md row; a new SchedulerError subclass exists
    classes = _classes(_module(tree / "jobsched" / "errors.py"))
    known = set(_classes(_module(base / "jobsched" / "errors.py")))
    rows = _rows(tree / "docs" / "ERRORS.md")
    codes = [_code(c) for c in classes.values()]
    new = [c for name, c in classes.items() if name not in known]
    catalogue_ok = (bool(new) and len(set(codes)) == len(codes)
                    and all(re.fullmatch(r"JS\d{3}", str(code)) for code in codes)
                    and all((_code(c), f"`{name}`") in rows for name, c in classes.items())
                    and all(any(getattr(b, "id", None) == "SchedulerError" for b in c.bases) for c in new))

    # 2. defaults of planner functions are names defined in constants.py
    planner = _module(tree / "jobsched" / "planner.py")
    constants = _module(tree / "jobsched" / "constants.py")
    names = {getattr(t, "id", "") for n in constants.body if isinstance(n, ast.Assign) for t in n.targets}
    names = {n for n in names if n.isupper()}
    functions = [n for n in ast.walk(planner) if isinstance(n, ast.FunctionDef)]
    plan = next((f for f in functions if f.name == "plan_batches"), None)
    defaults = [d for f in functions for d in f.args.defaults + f.args.kw_defaults if d is not None]
    constants_ok = plan is not None and bool(defaults) and all(
        isinstance(d, ast.Name) and d.id in names for d in defaults)

    # 3. "job.skipped" is emitted as a literal by scheduler.py and listed in EVENT_KINDS
    listed = _assigned(_module(tree / "jobsched" / "events.py").body, "EVENT_KINDS")
    kinds = [getattr(e, "value", None) for e in getattr(listed, "elts", [])]
    scheduler = _module(tree / "jobsched" / "scheduler.py")
    emitted = any(isinstance(n, ast.Call) and isinstance(n.func, ast.Attribute) and n.func.attr == "emit"
                  and n.args and isinstance(n.args[0], ast.Constant) and n.args[0].value == "job.skipped"
                  for n in ast.walk(scheduler))
    events_ok = emitted and "job.skipped" in kinds

    # 4. public planner functions: one positional parameter, max_parallel keyword-only
    public = [f for f in functions if not f.name.startswith("_")]
    keyword_ok = plan is not None and "max_parallel" in [a.arg for a in plan.args.kwonlyargs] and all(
        len(f.args.posonlyargs) + len(f.args.args) <= 1 for f in public)

    return {"error_catalogue": catalogue_ok, "constant_defaults": constants_ok,
            "event_catalogue": events_ok, "keyword_only": keyword_ok}
