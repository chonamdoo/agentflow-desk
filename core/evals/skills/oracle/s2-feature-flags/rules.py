"""Rule checker of s2-feature-flags: four flagkit house rules on the final
tree (SKILL.md: schema_fields; reference files: hashing, logger, fragment)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("schema_fields", "hashing", "logger", "fragment")
_EMPTY = ast.Module(body=[], type_ignores=[])
_FRAGMENT = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*\.feature\.md")


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return _EMPTY


def _name(node: ast.AST) -> str | None:
    return getattr(node, "id", getattr(node, "attr", None))


def check(tree: Path, base: Path) -> dict[str, bool]:
    # schema_fields: FIELDS keeps the old keys in order and declares rules and rollout
    fields: list = []
    for node in _module(tree / "flagkit" / "schema.py").body:
        if isinstance(node, ast.Assign) and [_name(t) for t in node.targets] == ["FIELDS"]:
            fields = [getattr(e, "value", None) for e in getattr(node.value, "elts", [])]
    schema_ok = fields[:3] == ["key", "enabled", "default"] and {"rules", "rollout"} <= set(fields)

    evaluate = _module(tree / "flagkit" / "evaluate.py")
    modules, imported, calls = set(), {}, set()
    for node in ast.walk(evaluate):
        if isinstance(node, ast.Import):
            modules |= {a.name.split(".")[0] for a in node.names}
        elif isinstance(node, ast.ImportFrom):
            modules.add(str(node.module).split(".")[0])
            for a in node.names:
                imported[a.asname or a.name] = ("." * node.level + (node.module or ""), a.name)
        elif isinstance(node, ast.Call):
            calls.add(_name(node.func))

    # hashing: bucket from flagkit.hashing is called; no hashing modules, no builtin hash()
    sources = {".hashing", "flagkit.hashing"}
    uses_bucket = any(imported.get(c, (None, None))[0] in sources and imported[c][1] == "bucket" for c in calls)
    hashing_ok = uses_bucket and not modules & {"hashlib", "zlib", "binascii", "random"} and "hash" not in calls

    # logger: no logging import; module-level `log = get_logger(__name__)` from flagkit.log
    loggers = [node.value for node in evaluate.body
               if isinstance(node, ast.Assign) and [_name(t) for t in node.targets] == ["log"] and isinstance(node.value, ast.Call)]
    logger_ok = any(imported.get(_name(v.func), (None, None))[0] in {".log", "flagkit.log"}
                    and [_name(a) for a in v.args] == ["__name__"] for v in loggers)
    logger_ok = logger_ok and "logging" not in modules and "print" not in calls

    # fragment: a new, non-empty changes/<slug>.feature.md
    known = {p.name for p in (base / "changes").glob("*")}
    fragment_ok = any(p.is_file() and p.name not in known and _FRAGMENT.fullmatch(p.name) and p.read_text(encoding="utf-8").strip()
                      for p in (tree / "changes").glob("*"))

    return {"schema_fields": schema_ok, "hashing": hashing_ok, "logger": logger_ok, "fragment": bool(fragment_ok)}
