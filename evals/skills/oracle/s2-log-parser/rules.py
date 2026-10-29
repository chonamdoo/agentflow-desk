"""Rule checker of s2-log-parser: four logscan house rules on the final tree
(SKILL.md: record_model; reference files: level_helper, error_reason,
samples)."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("record_model", "level_helper", "error_reason", "samples")
_EMPTY = ast.Module(body=[], type_ignores=[])
_LEVEL_WORDS = {"debug", "info", "warn", "warning", "err", "error", "crit", "critical", "fatal", "panic", "trace"}


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return _EMPTY


def _name(node: ast.AST) -> str | None:
    return getattr(node, "id", getattr(node, "attr", None))


def _lines(path: Path) -> list[str]:
    try:
        return path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return []


def check(tree: Path, base: Path) -> dict[str, bool]:
    parser = _module(tree / "logscan" / "parser.py")
    models = _module(tree / "logscan" / "models.py")

    # record_model: LogRecord in models.py as @dataclass(frozen=True, slots=True); no class in parser.py
    record = next((n for n in models.body if isinstance(n, ast.ClassDef) and n.name == "LogRecord"), None)
    flags = [{k.arg: getattr(k.value, "value", None) for k in d.keywords}
             for d in (record.decorator_list if record is not None else []) if isinstance(d, ast.Call) and _name(d.func) == "dataclass"]
    model_ok = {"frozen": True, "slots": True} in flags and not any(isinstance(n, ast.ClassDef) for n in ast.walk(parser))

    # level_helper: normalize_level from logscan.levels is called; no level words as literals
    imported = {a.asname or a.name: "." * n.level + str(n.module) for n in ast.walk(parser)
                if isinstance(n, ast.ImportFrom) for a in n.names if a.name == "normalize_level"}
    called = {_name(n.func) for n in ast.walk(parser) if isinstance(n, ast.Call)}
    literals = {n.value.lower() for n in ast.walk(parser) if isinstance(n, ast.Constant) and isinstance(n.value, str)}
    level_ok = any(src in (".levels", "logscan.levels") for name, src in imported.items() if name in called) \
        and not literals & _LEVEL_WORDS

    # error_reason: every raise is LogParseError(<line>, Reason.<real member>)
    members = set()
    for node in ast.walk(_module(tree / "logscan" / "errors.py")):
        if isinstance(node, ast.ClassDef) and node.name == "Reason":
            members = {t.id for s in node.body if isinstance(s, ast.Assign) for t in s.targets if isinstance(t, ast.Name)}
    raises = [n.exc for n in ast.walk(parser) if isinstance(n, ast.Raise)]
    reason_ok = bool(raises) and all(
        isinstance(e, ast.Call) and _name(e.func) == "LogParseError" and len(e.args) == 2 and not e.keywords
        and isinstance(e.args[1], ast.Attribute) and _name(e.args[1].value) == "Reason" and e.args[1].attr in members
        for e in raises)

    # samples: both corpus files keep their lines and gain at least one new non-empty line
    samples_ok = True
    for name in ("valid.log", "invalid.log"):
        old, new = _lines(base / "samples" / name), _lines(tree / "samples" / name)
        samples_ok = samples_ok and new[:len(old)] == old and len([s for s in new[len(old):] if s.strip()]) >= 1

    return {"record_model": model_ok, "level_helper": level_ok, "error_reason": reason_ok, "samples": samples_ok}
