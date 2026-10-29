"""C-skill run driver (design §17 C-skill): prepares one isolated workspace
per (task, arm), hands it to a host, judges the final tree with the external
oracle and records one result line. `FixtureHost` is the scripted agent of
the dry run (no model is called); `ClaudeHost` is the real host and is only
used after the budget is released.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import tempfile
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path

from . import budget, manifest, oracle

ARMS = ("on", "native", "off")
SKILL_NAME = "house-rules"


@dataclass
class RunResult:
    task: str
    stratum: str
    arm: str
    completed: bool               # the arm's own completion signal (§17 (c))
    success: bool                 # hidden tests (oracle)
    rules: dict[str, bool]
    usd: float | None             # None = unobserved (never 0)
    tokens: int | None
    wall_s: float
    drift: list[str] = field(default_factory=list)

    @property
    def valid(self) -> bool:
        """A pin drift or fallback makes the run `inconclusive` (§17)."""
        return not self.drift


def _git(cwd: Path, *args: str, home: Path) -> str:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
    out = subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True)
    return out.stdout.strip()


def prepare(task: str, arm: str, *, split: str, af_bin: Path | None, root: Path) -> tuple[Path, Path, dict]:
    """Fresh HOME and a history-free single-commit repo of the task; the
    arm decides where the skill bytes go (§17 arms). Returns (home, the
    checkout the agent works in, facts)."""
    if arm not in ARMS:
        raise ValueError(arm)
    home = root / "home"
    home.mkdir(parents=True)
    repo = root / "repo"
    shutil.copytree(oracle.task_dir(task, split) / "repo", repo)
    _git(repo, "init", "-q", "-b", "main", home=home)
    _git(repo, "add", "-A", home=home)
    _git(repo, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "task", home=home)
    skill = (oracle.task_dir(task, split) / "skill" / "SKILL.md").read_bytes()
    facts: dict = {}
    if arm == "native":
        target = repo / ".claude" / "skills" / SKILL_NAME
        target.mkdir(parents=True)
        (target / "SKILL.md").write_bytes(skill)  # untracked: the host's own location
        return home, repo, facts
    if arm == "off":
        return home, repo, facts
    if af_bin is None:
        raise ValueError("the on arm needs the af binary")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    subprocess.run([str(af_bin), "install"], cwd=repo, env=env, capture_output=True, text=True, check=True)
    local = repo / ".agent-flow" / "local-skills" / SKILL_NAME
    local.mkdir(parents=True)
    (local / "SKILL.md").write_bytes(skill)
    (repo / ".agent-flow" / "skills.local.yaml").write_text(
        f"skills:\n  - name: {SKILL_NAME}\n    source: path\n    path: .agent-flow/local-skills/{SKILL_NAME}\n"
        f"attach:\n  core-stage1@1:\n    work: [{SKILL_NAME}]\n", encoding="utf-8")
    spec = root / "spec.md"
    spec.write_text("- S1: the task statement is met (verify: manual)\n", encoding="utf-8")
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--spec", str(spec)],
                             cwd=repo, env=env, capture_output=True, text=True, check=False)
    if started.returncode != 0:
        raise RuntimeError(f"af start failed: {started.stdout} {started.stderr}")
    body = json.loads(started.stdout.splitlines()[0])
    facts.update(run=body["run"], ws=body["ws"]["path"], af=str(binary))
    # The on arm's observed treatment is what its own af run pinned (Codex
    # review P2): never the manifest pin itself.
    ledger = repo / ".git" / "agent-flow" / "runs" / body["run"] / "ledger.jsonl"
    for line in ledger.read_text(encoding="utf-8").splitlines():
        record = json.loads(line)
        if record.get("type") == "bundle.pinned":
            facts["treatment_digest"] = record["payload"]["graph"]["treatment_digest"]
    return home, Path(body["ws"]["path"]), facts


class FixtureHost:
    """The dry run's scripted agent: applies a solution overlay per arm,
    commits, and signals completion — no model, usd as configured."""

    name, version = "fixture", "0"

    def __init__(self, solution_by_arm: dict[str, str], usd: float | None = 0.0, complete: bool = True):
        self.solution_by_arm, self.usd, self.complete = solution_by_arm, usd, complete

    def run(self, task: str, arm: str, home: Path, checkout: Path, split: str, **_: object) -> dict:
        overlay = oracle.task_dir(task, split) / "solutions" / self.solution_by_arm[arm]
        shutil.copytree(overlay, checkout, dirs_exist_ok=True)
        _git(checkout, "add", "-A", "--", ".", ":!.claude", ":!.agent-flow", home=home)
        _git(checkout, "-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "work", home=home)
        if self.complete:
            (checkout / "RESULT.json").write_text('{"status": "done"}\n', encoding="utf-8")
        return {"completed": self.complete, "usd": self.usd, "tokens": None, "host_version": self.version,
                "host_binary_sha256": "0" * 64, "model_observed": "fixture", "fallback_used": False}


def run_one(host, task: str, stratum: str, arm: str, *, split: str = "dev", af_bin: Path | None = None,
            pins: dict | None = None, keep: Path | None = None) -> RunResult:
    """`keep` = a directory that receives the run's workspace for inspection
    (smoke); otherwise the workspace is a temp dir removed afterwards."""
    with tempfile.TemporaryDirectory(prefix=f"cskill-{task}-{arm}-") as tmp:
        root = Path(tmp) if keep is None else keep / f"{task}-{arm}"
        root.mkdir(parents=True, exist_ok=keep is not None)
        home, checkout, facts = prepare(task, arm, split=split, af_bin=af_bin, root=root)
        started = time.monotonic()
        task_text = (oracle.task_dir(task, split) / "task.md").read_text(encoding="utf-8")
        observed = host.run(task, arm, home, checkout, split, task_text=task_text, facts=facts)
        wall = time.monotonic() - started
        verdict = oracle.judge(task, checkout, split)
        observed = {**observed, "treatment_digest": facts.get("treatment_digest")}
        drift = manifest.drift(pins, observed, arm=arm) if pins else []
        return RunResult(task=task, stratum=stratum, arm=arm, completed=observed["completed"],
                         success=verdict.success, rules=verdict.rules, usd=observed["usd"],
                         tokens=observed["tokens"], wall_s=wall, drift=drift)


def run_plan(host, plan: list[tuple[str, str]], accountant: budget.Accountant, out: Path, **kw) -> list[RunResult]:
    """Run every (task, stratum) in all three arms, under the stop rule.
    A stratum left with an incomplete triple is reported as such, never
    analysed on whatever finished (§17 예산)."""
    results: list[RunResult] = []
    with out.open("a", encoding="utf-8") as sink:
        for task, stratum in plan:
            for arm in ARMS:
                if not accountant.can_launch():
                    return results
                result = run_one(host, task, stratum, arm, **kw)
                accountant.charge(result.usd)
                results.append(result)
                sink.write(json.dumps(asdict(result), sort_keys=True) + "\n")
    return results
