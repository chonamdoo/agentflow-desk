"""The task repo's own gate (design §17 C-skill Stage P 실행 규약): every
Python file compiles, and the repo's own tests pass. pytest when it is
importable; otherwise a minimal runner (module-level `test_*` functions
without parameters and `unittest.TestCase` classes). Standard library only.
"""

import importlib.util
import inspect
import sys

sys.dont_write_bytecode = True  # the gate leaves the checkout as it found it
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKIP = {".git", ".agent-flow", ".claude", "target", "__pycache__"}


def sources():
    for path in sorted(ROOT.rglob("*.py")):
        if not SKIP & set(path.relative_to(ROOT).parts):
            yield path


def tests():
    return [p for p in sources() if p.name.startswith("test_") or p.name.endswith("_test.py")]


def main() -> int:
    for path in sources():
        try:
            compile(path.read_bytes(), str(path), "exec", dont_inherit=True)
        except (SyntaxError, ValueError) as exc:
            print(f"{path}: {exc}")
            return 1
    found = tests()
    if not found:
        return 0
    if importlib.util.find_spec("pytest") is not None:
        import pytest
        sys.path.insert(0, str(ROOT))  # the repo's packages import as they do from its root
        return int(pytest.main(["--rootdir", str(ROOT), "-q", "-p", "no:cacheprovider", *map(str, found)]))
    sys.path.insert(0, str(ROOT))
    failed = 0
    for path in found:
        spec = importlib.util.spec_from_file_location(f"_check_{path.stem}", path)
        module = importlib.util.module_from_spec(spec)
        sys.path.insert(0, str(path.parent))
        try:
            spec.loader.exec_module(module)
        except Exception as exc:  # noqa: BLE001 - a test module that does not import fails the gate
            print(f"{path}: {exc!r}")
            failed += 1
            continue
        for name, fn in inspect.getmembers(module, inspect.isfunction):
            if name.startswith("test_") and fn.__module__ == module.__name__ \
                    and not inspect.signature(fn).parameters:
                try:
                    fn()
                except Exception as exc:  # noqa: BLE001
                    print(f"{path}::{name}: {exc!r}")
                    failed += 1
        suite = unittest.defaultTestLoader.loadTestsFromModule(module)
        if suite.countTestCases():
            result = unittest.TextTestRunner(verbosity=0).run(suite)
            failed += len(result.failures) + len(result.errors)
    return 1 if failed else 0


GATE_CASE = "cskill_gate"


def record_gate_case(code: int) -> None:
    """Inside agentFlow verify (`AF_VERIFY_JUNIT` set, design §17 Stage C 실행
    규약): add one testcase named `cskill_gate` whose outcome is this gate's
    own result, so a spec item `(verify: test cskill_gate)` means "the gate
    passed". pytest may already have written the file (PYTEST_ADDOPTS)."""
    import os
    target = os.environ.get("AF_VERIFY_JUNIT")
    if not target:
        return
    path = Path(target)
    case = (f'<testcase classname="cskill" name="{GATE_CASE}"/>' if code == 0 else
            f'<testcase classname="cskill" name="{GATE_CASE}"><failure message="gate exit {code}"/></testcase>')
    text = path.read_text(encoding="utf-8") if path.is_file() else ""
    if "</testsuite>" in text:
        at = text.rindex("</testsuite>")
        text = text[:at] + case + text[at:]
    else:
        text = f'<?xml version="1.0" encoding="utf-8"?><testsuites><testsuite name="cskill">{case}</testsuite></testsuites>'
    path.write_text(text, encoding="utf-8")


if __name__ == "__main__":
    code = main()
    record_gate_case(code)
    sys.exit(code)
