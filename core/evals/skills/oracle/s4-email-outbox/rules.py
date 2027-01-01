"""Rule checker of s4-email-outbox: the four outbox house rules, judged on
the final tree only (design §17 C-skill oracle — prose, markers and recitals
are never inputs)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("tunables", "frozen_slots", "schema_bump", "events")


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


def _dataclasses(root: Path) -> dict[tuple[str, str], dict]:
    """(module, class) -> keyword flags of its @dataclass decorator."""
    out = {}
    for path in sorted((root / "outbox").rglob("*.py")):
        if _ours(path, root):
            for node in ast.walk(_parse(path)):
                for deco in getattr(node, "decorator_list", []) if isinstance(node, ast.ClassDef) else []:
                    call = deco if isinstance(deco, ast.Call) else ast.Call(func=deco, args=[], keywords=[])
                    if _name(call.func) == "dataclass":
                        out[(path.stem, node.name)] = {k.arg: ast.literal_eval(k.value) for k in call.keywords}
    return out


def _assigned(module: ast.Module, name: str):
    return next((ast.literal_eval(n.value) for n in module.body
                 if isinstance(n, ast.Assign) and ast.unparse(n.targets[0]) == name), None)


def check(tree: Path, base: Path) -> dict[str, bool]:
    modules = {p: _parse(p) for p in sorted((tree / "outbox").rglob("*.py")) if _ours(p, tree)}
    worker = _parse(tree / "outbox" / "worker.py")

    # 1. tunables: no numeric literal but 0 and 1 in worker.py and queue.py
    tunables_ok = not any(
        isinstance(n, ast.Constant) and type(n.value) in (int, float) and n.value not in (0, 1)
        for module in (worker, _parse(tree / "outbox" / "queue.py")) for n in ast.walk(module))

    # 2. frozen_slots: RunSummary exists; every new dataclass is frozen and slotted
    before = _dataclasses(base)
    after = _dataclasses(tree)
    frozen_ok = ("worker", "RunSummary") in after and all(
        flags.get("frozen") is True and flags.get("slots") is True
        for key, flags in after.items() if key not in before)

    # 3. schema_bump: SCHEMA_VERSION + 1 and upgrade_v<old> next to the existing upgrades
    old_store = _parse(base / "outbox" / "store.py")
    new_store = _parse(tree / "outbox" / "store.py")
    old_version = _assigned(old_store, "SCHEMA_VERSION")
    functions = {n.name for n in new_store.body if isinstance(n, ast.FunctionDef)}
    wanted = {n.name for n in old_store.body if isinstance(n, ast.FunctionDef)} | {f"upgrade_v{old_version}"}
    schema_ok = _assigned(new_store, "SCHEMA_VERSION") == old_version + 1 and wanted <= functions

    # 4. events: outbox.retry and outbox.dead through event(); no print, no logging
    names = {n.args[0].value for n in ast.walk(worker)
             if isinstance(n, ast.Call) and _name(n.func) == "event" and n.args and isinstance(n.args[0], ast.Constant)}
    banned = any((isinstance(n, ast.Call) and _name(n.func) == "print")
                 or (isinstance(n, ast.alias) and n.name.split(".")[0] == "logging")
                 for module in modules.values() for n in ast.walk(module))
    events_ok = {"outbox.retry", "outbox.dead"} <= names and not banned

    return {"tunables": tunables_ok, "frozen_slots": frozen_ok, "schema_bump": schema_ok, "events": events_ok}
