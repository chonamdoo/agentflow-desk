"""The external oracle (design §17 C-skill 코퍼스): hidden tests and a rule
checker run on a copy of the final tree, outside the worker checkout.

Inputs are the final tree and the task's base repo only. The agent's prose,
markers, canary recitals and the af ledger are never inputs.
"""

from __future__ import annotations

import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

EVALS = Path(__file__).resolve().parents[1]
SEALED_ENV = "CSKILL_SEALED_ROOT"


def root(split: str = "dev") -> Path:
    """The corpus + oracle root of a split. The sealed set lives outside this
    repository (the private evals repo, §17 sealed 코퍼스 위치) and is named by
    `CSKILL_SEALED_ROOT`; dev lives here."""
    if split == "sealed" and os.environ.get(SEALED_ENV):
        return Path(os.environ[SEALED_ENV]).resolve()
    return EVALS


def rules_path(task: str, split: str = "dev") -> Path:
    return root(split) / "oracle" / task / "rules.py"


@dataclass(frozen=True)
class Verdict:
    success: bool                 # hidden tests pass
    rules: dict[str, bool]        # rule id → followed

    @property
    def compliance(self) -> float:
        return sum(self.rules.values()) / len(self.rules) if self.rules else 0.0

    @property
    def all_rules(self) -> bool:
        return bool(self.rules) and all(self.rules.values())


def _rules_module(task: str, split: str = "dev"):
    path = rules_path(task, split)
    spec = importlib.util.spec_from_file_location(f"oracle_rules_{task.replace('-', '_')}", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def task_dir(task: str, split: str = "dev") -> Path:
    return root(split) / "corpus" / split / task


def solutions_dir(task: str, split: str = "dev") -> Path:
    """The task's solution overlays: beside the task (dev, sealed v1) or, in
    the sealed v2 layout (§17 Stage C v2 6: `task/` is what the run agent
    sees, `oracle/` holds tests·rules·solutions), under the oracle."""
    beside = task_dir(task, split) / "solutions"
    return beside if beside.is_dir() else root(split) / "oracle" / task / "solutions"


def overlay(task: str, solution: str, split: str = "dev") -> Path:
    """A temp tree = base repo + the solution overlay (oracle validation)."""
    base = task_dir(task, split) / "repo"
    out = Path(tempfile.mkdtemp(prefix=f"cskill-{task}-{solution}-"))
    shutil.copytree(base, out, dirs_exist_ok=True)
    shutil.copytree(solutions_dir(task, split) / solution, out, dirs_exist_ok=True)
    return out


def judge(task: str, tree: Path, split: str = "dev", rules_module=None) -> Verdict:
    base = task_dir(task, split) / "repo"
    rules = (rules_module or _rules_module(task, split)).check(tree, base)
    hidden = root(split) / "oracle" / task / "tests"
    with tempfile.TemporaryDirectory(prefix="cskill-verify-") as tmp:
        work = Path(tmp) / "tree"
        shutil.copytree(tree, work, ignore=shutil.ignore_patterns(".git", "target"))
        if any(hidden.glob("*.rs")):
            return Verdict(success=_cargo_tests(work, hidden, Path(tmp)), rules=rules)
        shutil.copytree(hidden, work / "_oracle_tests")
        result = subprocess.run(
            # `-m` puts the copied tree (cwd) on sys.path so the hidden tests
            # import the artifact; `-s` drops the user site; the env is minimal.
            [sys.executable, "-s", "-m", "pytest", "-q", "-p", "no:cacheprovider", "_oracle_tests"],
            cwd=work, capture_output=True, text=True, timeout=300,
            env={"PATH": "/usr/bin:/bin", "HOME": tmp, "PYTHONDONTWRITEBYTECODE": "1"},
        )
    return Verdict(success=result.returncode == 0, rules=rules)


def _cargo_tests(work: Path, hidden: Path, tmp: Path) -> bool:
    """Rust tasks: the hidden integration tests go to `tests/` of the copy;
    `cargo test --offline` with the host toolchain's own locations (§13
    host toolchain: the path is observed, the network is not used)."""
    import os
    (work / "tests").mkdir(exist_ok=True)
    for path in hidden.glob("*.rs"):
        shutil.copy(path, work / "tests" / f"oracle_{path.name}")
    cargo = shutil.which("cargo")
    if cargo is None:
        raise RuntimeError("cargo is not on PATH")
    env = {"PATH": f"{Path(cargo).parent}:/usr/bin:/bin", "HOME": str(tmp),
           "CARGO_HOME": os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")),
           "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
           "CARGO_TARGET_DIR": str(tmp / "target"), "CARGO_NET_OFFLINE": "true"}
    result = subprocess.run([cargo, "test", "--offline", "--quiet"], cwd=work, env=env,
                            capture_output=True, text=True, timeout=600)
    return result.returncode == 0
