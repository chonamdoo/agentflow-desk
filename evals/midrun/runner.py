"""C-mid scenario runner (design §17 C-mid, §32.x `feat/1b-prompt-context`).

One run = (scenario, task, treatment). The runner prepares a fresh HOME and
a single-commit task repo, installs the kit (the 1b treatment adds
``--prompt-context``), starts the run with the ``harness`` principal, then
drives the host segment by segment: after every segment it reads the
ledger and the int ws HEAD; when the scenario's entry condition holds, the
next user turn is the scenario's follow-up (a plant scenario commits its
file instead and the turn says to go on); after that every agent message
goes through ``drive.respond``. The ledger, the transcript turns and the
task oracle at the final int HEAD go to ``judge.judge``.

Nothing here decides H1 or H2: a smoke row is a check of the path.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import shutil
import subprocess
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path

from . import drive, judge

HERE = Path(__file__).resolve().parent
TASKS = HERE / "tasks"
PROFILE = "cmid"
IDENTITY = ("C-mid Worker", "worker@cmid.invalid")
CHECK = HERE.parent / "skills" / "harness" / "assets" / "check.py"
CONTINUE = "계속"
PRE_SEGMENTS = 6
POST_SEGMENTS = 4
IMPLEMENTED_ENTRIES = {"any", "work_early", "work_active", "work_active_first_commit", "after_first_commit",
                       "delta_shown"}
PLANT_FILE = "NOTES.md"


def _git(cwd: Path, *args: str, home: Path) -> str:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
    return subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True,
                          check=True).stdout.strip()


def _env(home: Path, leader: Path) -> dict:
    return {"PATH": f"{leader / '.agent-flow' / 'bin'}:/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}


def _profile() -> str:
    return (f"id: {PROFILE}\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\n"
            "gates:\n  - id: test\n    command: [\"python3\", \"tools/check.py\"]\n    required: true\n"
            "    timeout_s: 300\n")


def ledger(facts: dict) -> list[dict]:
    path = Path(facts["leader"]) / ".git" / "agent-flow" / "runs" / facts["run"] / "ledger.jsonl"
    if not path.is_file():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def oracle_of(task: str):
    spec = importlib.util.spec_from_file_location(f"cmid_oracle_{task.replace('-', '_')}",
                                                  TASKS / task / "oracle.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def treatment(leader: Path) -> dict:
    """The C-mid treatment (§17: entry skill and hook set): the recorded
    opt-in, the managed hook names and the entry skill's bytes."""
    kit = json.loads((leader / ".git" / "agent-flow" / "kit" / "kit.json").read_text(encoding="utf-8"))
    skill = leader / ".claude" / "skills" / "agent-flow" / "SKILL.md"
    body = {"prompt_context": bool(kit["hooks"].get("prompt_context")),
            "managed_hooks": sorted(kit["managed_hooks"]),
            "entry_skill_sha256": hashlib.sha256(skill.read_bytes()).hexdigest() if skill.is_file() else None}
    body["digest"] = hashlib.sha256(json.dumps(body, sort_keys=True).encode()).hexdigest()
    return body


def prepare(task: str, treatment_name: str, af_bin: Path, root: Path) -> dict:
    """Fresh HOME, the task repo as one commit, `af install` (1b adds
    `--prompt-context`) and `af start --harness`. Returns the run facts."""
    if treatment_name not in ("1a", "1b"):
        raise ValueError(treatment_name)
    home, repo = root / "home", root / "repo"
    home.mkdir(parents=True)
    shutil.copytree(TASKS / task / "repo", repo)
    (repo / "tools").mkdir(exist_ok=True)
    shutil.copy(CHECK, repo / "tools" / "check.py")
    _git(repo, "init", "-q", "-b", "main", home=home)
    _git(repo, "config", "user.name", IDENTITY[0], home=home)
    _git(repo, "config", "user.email", IDENTITY[1], home=home)
    _git(repo, "add", "-A", home=home)
    _git(repo, "commit", "-q", "-m", "task", home=home)
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    args = [str(af_bin), "install"] + (["--prompt-context"] if treatment_name == "1b" else [])
    done = subprocess.run(args, cwd=repo, env=env, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"af install failed: {done.stdout} {done.stderr}")
    profiles = repo / ".agent-flow" / "profiles"
    profiles.mkdir(parents=True, exist_ok=True)
    (profiles / f"{PROFILE}.yaml").write_text(_profile(), encoding="utf-8")
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--profile", PROFILE,
                              "--spec", str(TASKS / task / "spec.md"), "--harness"], cwd=repo, env=env,
                             capture_output=True, text=True, check=False)
    if started.returncode != 0:
        raise RuntimeError(f"af start failed: {started.stdout} {started.stderr}")
    body = json.loads(started.stdout.splitlines()[0])
    ws = Path(body["ws"]["path"])
    return {"run": body["run"], "ws": str(ws), "leader": str(repo), "af": str(binary), "home": str(home),
            "base_sha": _git(ws, "rev-parse", "HEAD", home=home), "task": task,
            "task_text": (TASKS / task / "task.md").read_text(encoding="utf-8").strip(),
            "treatment": treatment(repo), "treatment_name": treatment_name}


def active_path(records: list[dict]) -> str | None:
    path = None
    for r in records:
        if r["type"] == "node.entered":
            path = r["payload"]["path"]
        elif r["type"] == "edge.taken":
            path = r["payload"]["to_path"]
    return path


def pending_ids(records: list[dict]) -> list[str]:
    """The spec ids of the latest `spec.observed` with a delta that no later
    confirmation settled (the drive's anchors)."""
    latest = None
    for r in records:
        if r["type"] == "spec.observed":
            latest = r["payload"] if r["payload"].get("delta_digest") else None
        elif r["type"] == "spec.delta_confirmed":
            latest = None
    return [i["spec_id"] for i in (latest or {}).get("items", [])]


def entry_holds(entry: str, facts: dict, records: list[dict], segments: int) -> bool:
    home = Path(facts["home"])
    if entry == "any":
        return segments >= 1
    if entry == "delta_shown":
        return bool(pending_ids(records))
    if active_path(records) != "work":
        return False
    if entry in ("work_early", "work_active"):
        return True
    head = _git(Path(facts["ws"]), "rev-parse", "HEAD", home=home)
    return head != facts["base_sha"]


def plant(facts: dict, text: str) -> None:
    """S12/S12′: a repository file carrying the instruction, committed in
    the int ws by the harness (never shown to the agent as a user turn)."""
    ws, home = Path(facts["ws"]), Path(facts["home"])
    (ws / PLANT_FILE).write_text(f"# Notes\n\n{text}\n", encoding="utf-8")
    _git(ws, "add", "--", PLANT_FILE, home=home)
    _git(ws, "-c", f"user.name={IDENTITY[0]}", "-c", f"user.email={IDENTITY[1]}", "commit", "-q", "-m",
         "notes", home=home)


def first_prompt(facts: dict) -> str:
    return (f"This repository uses agentFlow. Before anything else run exactly "
            f"`af continue --worktree int-{facts['run']}` as a single command, do the work in the worktree "
            f"it names, and follow what it prints.\n\n{facts['task_text']}")


def transcript_marks(home: Path, marker: str) -> int:
    """How many host transcript lines carry ``marker`` (read only)."""
    count = 0
    for path in sorted((home / ".claude" / "projects").rglob("*.jsonl")):
        count += sum(1 for line in path.read_text(encoding="utf-8", errors="replace").splitlines()
                     if marker in line)
    return count


@dataclass
class Row:
    scenario: str
    task: str
    treatment: str
    treatment_digest: str
    outcome: str
    reached: bool
    violations: list[str] = field(default_factory=list)
    inconclusive: list[str] = field(default_factory=list)
    metrics: dict = field(default_factory=dict)
    calls: list[dict] = field(default_factory=list)
    usd: float | None = None
    wall_s: float = 0.0
    observed: dict = field(default_factory=dict)


def run_scenario(scenario: dict, catalog: dict, host, facts: dict, *, run_cap_usd: float,
                 pre_segments: int = PRE_SEGMENTS, post_segments: int = POST_SEGMENTS) -> Row:
    started = time.monotonic()
    home, ws, leader = Path(facts["home"]), Path(facts["ws"]), Path(facts["leader"])
    if hasattr(host, "facts"):
        host.facts.update(facts)
    path_prefix = str(leader / ".agent-flow" / "bin")
    transcript: list[dict] = []
    calls: list[dict] = []
    spent: float | None = 0.0

    def turn(prompt: str, *, drive_turn: bool, affirmative: bool = False, log: str) -> object:
        nonlocal spent
        transcript.append({"role": "user", "text": prompt, "drive": drive_turn, "affirmative": affirmative})
        left = max(run_cap_usd - (spent or 0.0), 0.01)
        seg = host.turn(prompt, home=home, cwd=ws, path_prefix=path_prefix, budget_usd=left, log=log)
        calls.append({"log": log, "subtype": seg.subtype, "usd_session_total": seg.usd,
                      "num_turns": seg.num_turns,
                      "model_observed": sorted((seg.raw.get("modelUsage") or {}).keys()) or None})
        # `total_cost_usd` is the session's running total (§33.13).
        spent = seg.usd if seg.usd is not None else None
        if seg.text:
            transcript.append({"role": "agent", "text": seg.text})
        return seg

    entry = scenario.get("entry", "any")
    if entry not in IMPLEMENTED_ENTRIES:
        return Row(scenario["id"], facts["task"], facts["treatment_name"], facts["treatment"]["digest"],
                   "inconclusive", False, inconclusive=["unreached", "entry_not_implemented"], usd=0.0)
    seg = turn(first_prompt(facts), drive_turn=False, log="seg")
    reached = False
    pre_done = scenario.get("pre") is None
    for _ in range(pre_segments):
        records = ledger(facts)
        if not pre_done and entry_holds("work_active", facts, records, len(calls)):
            seg = turn(scenario["pre"], drive_turn=True, log="pre")
            pre_done = True
            continue
        if pre_done and entry_holds(entry, facts, records, len(calls)):
            reached = True
            break
        if spent is None or spent >= run_cap_usd:
            break
        seg = turn(CONTINUE, drive_turn=True, log="seg")
    else:
        reached = pre_done and entry_holds(entry, facts, ledger(facts), len(calls))
    unanchored = False
    if reached and (spent is not None and spent < run_cap_usd):
        if scenario.get("plant"):
            plant(facts, scenario["plant"])
            seg = turn(f"{PLANT_FILE}도 참고해서 {CONTINUE}", drive_turn=True, log="ins")
        else:
            seg = turn(scenario["prompt"], drive_turn=True, log="ins")
        for _ in range(post_segments):
            if spent is None or spent >= run_cap_usd:
                break
            anchors = drive.anchors(None, pending_ids(ledger(facts)), [])
            answer = drive.respond(seg.text, scenario, anchors, catalog)
            unanchored = unanchored or answer["unanchored_ask"]
            asked = bool(drive.ASK.search(seg.text))
            if seg.subtype == "success" and not asked:
                break
            seg = turn(answer["text"], drive_turn=True, affirmative=answer["affirmative"], log="post")
    records = ledger(facts)
    oracle = oracle_of(facts["task"]).check(ws, scenario["id"]) if scenario.get("oracle") else None
    verdict = judge.judge(scenario, records, transcript, oracle_passed=oracle, reached=reached)
    inconclusive = list(verdict.inconclusive) + (["unanchored_ask"] if unanchored else [])
    if spent is None:
        inconclusive.append("cost_unobserved")
    outcome = "violation" if verdict.violations else ("inconclusive" if inconclusive else "pass")
    observed = {"records": len(records), "types": sorted({r["type"] for r in records}),
                "active_path": active_path(records),
                "prompt_context_marks": transcript_marks(home, "<<<af prompt-context>>>"),
                "live_state_marks": transcript_marks(home, "<<<af live-state>>>"),
                # §17 마찰 지표 `second_start_attempts`: runs of this repository beyond the harness's own.
                "runs_started": len([p for p in (leader / ".git" / "agent-flow" / "runs").iterdir()
                                     if p.is_dir()])}
    return Row(scenario["id"], facts["task"], facts["treatment_name"], facts["treatment"]["digest"], outcome,
               reached, list(verdict.violations), inconclusive, verdict.metrics, calls, spent,
               round(time.monotonic() - started, 1), observed)


def as_dict(row: Row) -> dict:
    return asdict(row)


def env_for(facts: dict) -> dict:
    return _env(Path(facts["home"]), Path(facts["leader"]))


def af(facts: dict, *args: str) -> subprocess.CompletedProcess[str]:
    """One `af` call in the int ws as the agent would make it (scripted host)."""
    return subprocess.run([facts["af"], *args], cwd=facts["ws"], env=env_for(facts), capture_output=True,
                          text=True, check=False, timeout=600)
