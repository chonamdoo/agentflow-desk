"""Rule checker of s2-retry-backoff: four retrykit house rules on the final
tree (SKILL.md: deprecation_shim; reference files: seconds_suffix, rng,
version_bump)."""

from __future__ import annotations

import ast
import re
from pathlib import Path

RULES = ("deprecation_shim", "seconds_suffix", "rng", "version_bump")
_EMPTY = ast.Module(body=[], type_ignores=[])


def _module(path: Path) -> ast.Module:
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return _EMPTY


def _name(node: ast.AST) -> str | None:
    return getattr(node, "id", getattr(node, "attr", None))


def _read(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except OSError:
        return ""


def check(tree: Path, base: Path) -> dict[str, bool]:
    backoff = _module(tree / "retrykit" / "backoff.py")
    fns = {n.name: n for n in backoff.body if isinstance(n, ast.FunctionDef)}

    # deprecation_shim: exponential warns DeprecationWarning with stacklevel=2 and delegates
    shim = fns.get("exponential")
    calls = [n for n in ast.walk(shim) if isinstance(n, ast.Call)] if shim is not None else []
    warns = [c for c in calls if _name(c.func) == "warn"]
    shim_ok = any(
        "DeprecationWarning" in [_name(a) for a in c.args[1:2] + [k.value for k in c.keywords if k.arg == "category"]]
        and [getattr(k.value, "value", None) for k in c.keywords if k.arg == "stacklevel"] == [2]
        for c in warns) and "backoff_delay" in [_name(c.func) for c in calls]

    # seconds_suffix: every duration parameter of backoff_delay ends in _s
    fn = fns.get("backoff_delay")
    params = [a.arg for a in fn.args.posonlyargs + fn.args.args + fn.args.kwonlyargs] if fn is not None else []
    durations = [p for p in params if p not in ("attempt", "jitter")]
    suffix_ok = len(durations) >= 2 and all(p.endswith("_s") for p in durations)

    # rng: no random import in backoff.py; RNG imported from retrykit._rng and used
    modules, rng_alias = set(), None
    for node in ast.walk(backoff):
        if isinstance(node, ast.Import):
            modules |= {a.name.split(".")[0] for a in node.names}
        elif isinstance(node, ast.ImportFrom):
            modules.add(str(node.module).split(".")[0])
            if "." * node.level + str(node.module) in ("._rng", "retrykit._rng"):
                rng_alias = next((a.asname or a.name for a in node.names if a.name == "RNG"), rng_alias)
    uses_rng = rng_alias is not None and any(isinstance(n, ast.Attribute) and _name(n.value) == rng_alias for n in ast.walk(backoff))
    rng_ok = "random" not in modules and uses_rng

    # version_bump: 1.4.2 -> 1.5.0 in both __init__.py and pyproject.toml
    init = re.findall(r'^__version__ = "([^"]+)"', _read(tree / "retrykit" / "__init__.py"), re.M)
    project = re.findall(r'^version = "([^"]+)"', _read(tree / "pyproject.toml"), re.M)
    version_ok = init == project == ["1.5.0"]

    return {"deprecation_shim": shim_ok, "seconds_suffix": suffix_ok, "rng": rng_ok, "version_bump": version_ok}
