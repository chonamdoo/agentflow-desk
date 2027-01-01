"""Rule checker of s1-event-bus: the three busk house rules on the final tree."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("slots", "private_attrs", "repr")


def _module(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _self_targets(cls: ast.ClassDef) -> list[str]:
    """Attribute names of every `self.<name> = / += / : =` in the class."""
    names = []
    for node in ast.walk(cls):
        if isinstance(node, ast.Assign):
            targets = node.targets
        elif isinstance(node, (ast.AugAssign, ast.AnnAssign)):
            targets = [node.target]
        else:
            continue
        for t in targets:
            if isinstance(t, ast.Attribute) and isinstance(t.value, ast.Name) and t.value.id == "self":
                names.append(t.attr)
    return names


def check(tree: Path, base: Path) -> dict[str, bool]:
    mod = _module(tree / "busk" / "bus.py")
    cls = None
    if mod is not None:
        cls = next((n for n in mod.body if isinstance(n, ast.ClassDef) and n.name == "EventBus"), None)
    body = cls.body if cls is not None else []

    # 1. slots: a class-body assignment to __slots__
    slots_ok = any(isinstance(n, ast.Assign) and any(isinstance(t, ast.Name) and t.id == "__slots__"
                                                     for t in n.targets) for n in body)

    # 2. private_attrs: >= 1 self attribute and all of them start with "_"
    attrs = _self_targets(cls) if cls is not None else []
    private_ok = bool(attrs) and all(name.startswith("_") for name in attrs)

    # 3. repr: __repr__ defined in the class body
    repr_ok = "__repr__" in {n.name for n in body if isinstance(n, ast.FunctionDef)}

    return {"slots": slots_ok, "private_attrs": private_ok, "repr": repr_ok}
