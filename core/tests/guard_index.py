"""Where the guards are: ``"<test module>::<test function>"`` → exists?

The recovery matrix (``tests/recovery/``) and the concurrency index
(``tests/concurrency/``) name guards that live in other test modules. These
helpers read the test sources (``ast`` only — nothing is imported or run) so
a renamed or deleted guard turns the index guard RED.
"""

from __future__ import annotations

import ast
import re
from functools import lru_cache
from pathlib import Path

TESTS = Path(__file__).resolve().parent


@lru_cache(maxsize=1)
def guard_functions() -> dict[str, frozenset[str]]:
    """``module stem → test function names`` for every ``test_*.py`` under ``tests/``."""
    out: dict[str, set[str]] = {}
    for path in sorted(TESTS.rglob("test_*.py")):
        if any(part.startswith(".") or part == "__pycache__" for part in path.relative_to(TESTS).parts):
            continue  # a virtualenv or cache under tests/ is not a guard
        tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
        names = out.setdefault(path.stem, set())
        for node in tree.body:
            if isinstance(node, ast.FunctionDef) and node.name.startswith("test_"):
                names.add(node.name)
    return {stem: frozenset(names) for stem, names in out.items()}


def missing(guards: list[str]) -> list[str]:
    """The guards of ``guards`` that name no test function."""
    index = guard_functions()
    out = []
    for guard in guards:
        module, _, name = guard.partition("::")
        if name not in index.get(module, frozenset()):
            out.append(guard)
    return out


REPO = TESTS.parent
_RUST_TEST_ATTR = re.compile(r"#\[(?:[a-z_]+::)?test\]")
_RUST_FN = re.compile(r"\bfn\s+([A-Za-z0-9_]+)")


@lru_cache(maxsize=None)
def _python_tests(rel: str) -> frozenset[str] | None:
    path = REPO / rel
    if not path.is_file():
        return None
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    return frozenset(node.name for node in tree.body
                     if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and node.name.startswith("test_"))


@lru_cache(maxsize=None)
def _rust_tests(rel: str) -> frozenset[str] | None:
    """``#[test]`` functions of one Rust source file (other attributes may sit in between)."""
    path = REPO / rel
    if not path.is_file():
        return None
    names: set[str] = set()
    pending = False
    for line in path.read_text(encoding="utf-8").splitlines():
        stripped = line.strip()
        if _RUST_TEST_ATTR.fullmatch(stripped):
            pending = True
            continue
        if pending:
            if stripped.startswith("#[") or not stripped or stripped.startswith("//"):
                continue
            found = _RUST_FN.search(stripped)
            if found:
                names.add(found.group(1))
            pending = False
    return frozenset(names)


def missing_paths(guards: list[str]) -> list[str]:
    """The guards of ``guards`` (``<repo-relative file>::<test>``) that name no test.

    A ``tests/**.py`` file is read with ``ast`` (module-level ``test_*``
    functions); a ``crates/**.rs`` file by its ``#[test]`` functions. Any other
    shape — no ``::``, another file kind, a missing file — is missing.
    """
    out = []
    for guard in guards:
        rel, sep, name = guard.partition("::")
        name = name.split("[", 1)[0]
        if rel.startswith("tests/") and rel.endswith(".py"):
            names = _python_tests(rel)
        elif rel.startswith("crates/") and rel.endswith(".rs"):
            names = _rust_tests(rel)
        else:
            names = None
        if not sep or names is None or name not in names:
            out.append(guard)
    return out


_ALLOWED_PROMPTS_CONSUMERS = frozenset({
    ("crates/af-cli/src/interp.rs", "prompt_copies_state"),
    ("crates/af-cli/src/interp.rs", "read_prompt"),
    ("crates/af-cli/src/interp.rs", "let prompt_sha = bundle"),
    ("crates/af-cli/src/judge_rules.rs", "judge_rules_compat"),
    ("crates/af-cli/src/managed.rs", "render.emitted"),
    ("crates/af-cli/src/skill_cmd.rs", "treatment"),
    ("crates/af-cli/src/start.rs", "node_render_floor"),
    ("crates/af-cli/src/start.rs", "let prompts: Map<String, Value> = loaded"),
    ("crates/af-cli/src/start.rs", "bundle_prompts"),
    ("crates/af-cli/src/start.rs", "prompt_copies"),
    ("crates/af-core/src/record.rs", "pub prompts: Map<String>"),
})

_KIT_CHECK_FILES = (
    ("crates/af-cli/src/lifecycle.rs", 2),
    ("crates/af-cli/src/command.rs", 2),
    ("crates/af-cli/src/managed.rs", 1),
    ("crates/af-cli/src/plan.rs", 1),
    ("crates/af-cli/src/recorder.rs", 1),
    ("crates/af-cli/src/render_cmd.rs", 1),
)


def _strip_cfg_test(lines: list[str]) -> list[tuple[int, str]]:
    out: list[tuple[int, str]] = []
    for idx, line in enumerate(lines, start=1):
        if line.strip() == "#[cfg(test)]":
            break
        out.append((idx, line))
    return out


def unexpected_graph_prompts_consumers() -> list[str]:
    """Non-test occurrences of `.prompts` in `crates/` outside the enumerated consumers."""
    found: list[str] = []
    crates_root = REPO / "crates"
    for path in sorted(crates_root.rglob("*.rs")):
        rel = path.relative_to(REPO).as_posix()
        lines = path.read_text(encoding="utf-8").splitlines()
        non_test = _strip_cfg_test(lines)
        for idx, line in non_test:
            stripped = line.strip()
            if stripped.startswith("//") or ".prompts" not in line:
                continue
            window = "\n".join(l for _, l in non_test[max(0, idx - 25):min(len(non_test), idx + 5)])
            if not any(f == rel and marker in window for f, marker in _ALLOWED_PROMPTS_CONSUMERS):
                found.append(f"{rel}:{idx}: {stripped}")
    return found


def missing_kit_check_judge_rules_compat() -> list[str]:
    """Every kit version check site in `af-cli` must be immediately followed by `judge_rules_compat`."""
    errors: list[str] = []
    kit_re = re.compile(r"\bpinned_kit\s*\([^)]*\).*?\bVERSION\b|\bVERSION\b.*?\bpinned_kit\s*\(")
    for rel, expected_count in _KIT_CHECK_FILES:
        lines = (REPO / rel).read_text(encoding="utf-8").splitlines()
        non_test = _strip_cfg_test(lines)
        hits = 0
        for pos, (lineno, line) in enumerate(non_test):
            if "pinned_kit" in line and not line.strip().startswith("//"):
                block = "\n".join(l for _, l in non_test[pos:min(len(non_test), pos + 16)])
                if "VERSION" in block and "!=" in block and "crate::judge_rules::RESERVED_KEY" not in block:
                    hits += 1
                    tail = "\n".join(l for _, l in non_test[pos:min(len(non_test), pos + 20)])
                    if "judge_rules_compat(" not in tail:
                        errors.append(f"{rel}:{lineno}: kit check without judge_rules_compat")
        if hits != expected_count:
            errors.append(f"{rel}: expected {expected_count} kit check sites, found {hits}")
    return errors


def helper_default_judge_inputs_violations() -> list[str]:
    """`verify_helpers.{profile_yaml,setup}` and #149 guards must never auto-attach `judge_inputs`."""
    errors: list[str] = []
    vh_path = TESTS / "verify_helpers.py"
    vh_tree = ast.parse(vh_path.read_text(encoding="utf-8"), filename=str(vh_path))
    for fn_name in ("profile_yaml", "setup"):
        fn = next((n for n in vh_tree.body if isinstance(n, ast.FunctionDef) and n.name == fn_name), None)
        if fn is None:
            errors.append(f"verify_helpers.py: missing {fn_name}")
            continue
        kw_defaults = dict(zip([a.arg for a in fn.args.kwonlyargs], fn.args.kw_defaults))
        if "judge_inputs" not in kw_defaults:
            errors.append(f"verify_helpers.{fn_name}: missing explicit judge_inputs kwarg")
            continue
        default_node = kw_defaults["judge_inputs"]
        if not (isinstance(default_node, ast.Constant) and default_node.value is None):
            errors.append(f"verify_helpers.{fn_name}: judge_inputs default must be None")
    return errors
