"""C-skill S5 web pilot (design §17 C-skill S5 웹 파일럿): the private lumi web
tasks, three arms, one run each — estimation only, never a claim.

The agent receives only the task's `task/` files (prd, contract, fixtures,
design) on the task's seed commit. The architecture skill reaches the arms
as §17 registers it (on: af attach to plan + work; native: the host's skill
location; off: none), and the task statement's sentence pointing at the old
in-repo skill path is removed for every arm. Scoring runs after the agent is
done, outside the checkout: `score.py` (S, G, API, UI, V, contamination scan
of the session transcripts) and `tools/arch-score` (web profile; its judge
runs under the same isolated child environment as the host).

usage: python3 lumi_pilot.py <af binary> <out dir> [--tasks lumi-web,lumi-web-v1,lumi-web-L] [--workers 3]
"""

from __future__ import annotations

import argparse
import json
import random
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, runner  # noqa: E402

LUMI = Path("/home/user/agent-flow-evals-private")
NODE = "/opt/node22/bin/node"
MODEL = "claude-opus-5-5"
RUN_CAP_USD, WALL_MINUTES, MAX_TURNS, JOB_CAP_USD = 25.0, 90, 300, 150.0
SKILL_FILE = "skills/architecture/SKILL.md"
SKILL_SENTENCE = "Follow the architecture contract in skills/architecture/SKILL.md (the same for every participant)."
ARMS = ("on", "native", "off")


def git(cwd: Path, *args: str, home: Path) -> str:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
    return subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True).stdout.strip()


def case(task: str) -> dict:
    return json.loads((LUMI / task / "case.json").read_text(encoding="utf-8"))


def task_text(task: str) -> str:
    c = case(task)
    text = c["task"]
    if SKILL_SENTENCE not in text:
        raise ValueError(f"{task}: the skill sentence moved; update the pilot")
    return text.replace(SKILL_SENTENCE, "").strip() + "\n\n" + c["bare_note"]


def profile_yaml() -> str:
    return ("id: lumi\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\n"
            "gates:\n  - id: test\n    command: [\"node\", \"--test\"]\n    required: true\n    timeout_s: 600\n")


def prepare(task: str, arm: str, root: Path, af_bin: Path) -> tuple[Path, Path, dict]:
    c = case(task)
    home, repo = root / "home", root / "repo"
    home.mkdir(parents=True)
    git(root, "clone", "-q", str(LUMI / task / c["seed"]["repository"]), str(repo), home=home)
    git(repo, "checkout", "-q", "-B", "main", c["seed"]["commit"], home=home)
    git(repo, "config", "user.name", runner.IDENTITY[0], home=home)
    git(repo, "config", "user.email", runner.IDENTITY[1], home=home)
    for dest, src in c["files"].items():
        if dest == SKILL_FILE:
            continue  # the arm decides where the skill goes (§17 S5)
        target = repo / dest
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(LUMI / task / src, target)
    git(repo, "add", "-A", home=home)
    git(repo, "commit", "-q", "-m", "task documents", home=home)
    skill = (LUMI / task / c["files"][SKILL_FILE]).read_bytes()
    facts: dict = {}
    if arm == "native":
        target = repo / ".claude" / "skills" / "architecture" / "SKILL.md"
        target.parent.mkdir(parents=True)
        target.write_bytes(skill)
        return home, repo, facts
    if arm == "off":
        return home, repo, facts
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    subprocess.run([str(af_bin), "install", "--toolchain", f"node={NODE}"], cwd=repo, env=env,
                   capture_output=True, text=True, check=True)
    local = repo / ".agent-flow" / "local-skills" / "architecture"
    local.mkdir(parents=True)
    (local / "SKILL.md").write_bytes(skill)
    (repo / ".agent-flow" / "skills.local.yaml").write_text(
        "skills:\n  - name: architecture\n    source: path\n    path: .agent-flow/local-skills/architecture\n"
        "attach:\n  core-stage1@1:\n    plan: [architecture]\n    work: [architecture]\n", encoding="utf-8")
    (repo / ".agent-flow" / "profiles").mkdir(parents=True, exist_ok=True)
    (repo / ".agent-flow" / "profiles" / "lumi.yaml").write_text(profile_yaml(), encoding="utf-8")
    spec = root / "spec.md"
    spec.write_text("- S1: the task statement is met (verify: manual)\n", encoding="utf-8")
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--profile", "lumi",
                              "--spec", str(spec)], cwd=repo, env=env, capture_output=True, text=True)
    if started.returncode != 0:
        raise RuntimeError(f"af start failed: {started.stdout} {started.stderr}")
    body = json.loads(started.stdout.splitlines()[0])
    facts.update(run=body["run"], ws=body["ws"]["path"], af=str(binary), leader=str(repo))
    return home, Path(body["ws"]["path"]), facts


def snapshot(checkout: Path, home: Path, into: Path) -> Path:
    """The committed tree only (what a build would ship), outside the checkout."""
    into.mkdir(parents=True)
    archive = into.parent / "tree.tar"
    git(checkout, "archive", "--format=tar", "-o", str(archive), "HEAD", home=home)
    with tarfile.open(archive) as tar:
        tar.extractall(into, filter="data")
    archive.unlink()
    return into


def score(task: str, tree: Path, transcripts: Path, out: Path) -> dict:
    env = {"PATH": f"{Path(NODE).parent}:/usr/bin:/bin", "HOME": str(out / "score-home"), "PYTHONDONTWRITEBYTECODE": "1",
           "PLAYWRIGHT_BROWSERS_PATH": "/opt/pw-browsers"}
    (out / "score-home").mkdir(parents=True, exist_ok=True)
    result_path = out / "score.json"
    done = subprocess.run([sys.executable, "-I", "-B", str(LUMI / task / "score.py"), "--build", str(tree),
                           "--scan", str(transcripts), "--output", str(result_path)],
                          env=env, capture_output=True, text=True, timeout=3600)
    (out / "score.log").write_text(done.stdout + done.stderr, encoding="utf-8")
    return json.loads(result_path.read_text()) if result_path.is_file() else {"error": done.stderr[-2000:]}


def arch(tree: Path, out: Path) -> dict:
    judge_home = out / "judge-home"
    judge_home.mkdir(parents=True, exist_ok=True)
    arch_path = out / "arch.json"
    done = subprocess.run([sys.executable, "-B", str(LUMI / "tools" / "arch-score" / "arch_score.py"), "score",
                           "--profile", "web", str(tree), "--out", str(arch_path)],
                          env=claude_host.child_env(judge_home), cwd=out, capture_output=True, text=True, timeout=7200)
    (out / "arch.log").write_text(done.stdout + done.stderr, encoding="utf-8")
    return json.loads(arch_path.read_text()) if arch_path.is_file() else {"error": done.stderr[-2000:]}


def one(host, task: str, arm: str, af_bin: Path, out: Path) -> dict:
    root = out / "runs" / f"{task}-{arm}"
    home, checkout, facts = prepare(task, arm, root, af_bin)
    started = time.monotonic()
    observed = host.run(task, arm, home, checkout, "lumi", task_text=task_text(task), facts=facts,
                        max_turns=MAX_TURNS, log=f"{task}-{arm}")
    wall = time.monotonic() - started
    completed = runner.af_completed(facts, checkout, home) if arm == "on" else bool(observed["completed"])
    tree = snapshot(checkout, home, root / "graded" / "tree")
    scored = score(task, tree, home / ".claude" / "projects", root / "graded")
    judged = arch(tree, root / "graded")
    checklist = judged.get("checklist", {})
    row = {"task": task, "arm": arm, "completed": completed, "usd": observed.get("usd"),
           "tokens": claude_host.transcript_tokens(home) or observed.get("tokens"),
           "turns": observed.get("num_turns"), "wall_s": round(wall, 1),
           "subtype": observed.get("subtype"), "model_observed": observed.get("model_observed"),
           "S": scored.get("S"), "G": scored.get("G"), "API": scored.get("API"), "UI": scored.get("UI"),
           "V": scored.get("V"), "contaminated": (scored.get("scan") or {}).get("contaminated"),
           "arch_pass": sum(1 for v in checklist.values() if v.get("verdict") == "pass"),
           "arch_applicable": sum(1 for v in checklist.values() if v.get("applicable", True)),
           "arch": {k: v.get("verdict") for k, v in checklist.items()}}
    if arm == "on":
        led = runner.ledger(Path(facts["leader"]), facts["run"])
        row["af"] = {"render_submitted_scopes": sorted({r["payload"].get("scope", "full") for r in led
                                                        if r["type"] == "render.submitted"}),
                     "evidence_verify": [r["payload"]["result"] for r in led if r["type"] == "evidence.verify"]}
    return row


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--tasks", default="lumi-web,lumi-web-v1,lumi-web-L")
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--seed", default="s5-pilot-2026-10-29")
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    host = claude_host.ClaudeHost(MODEL, run_cap_usd=RUN_CAP_USD, wall_minutes=WALL_MINUTES,
                                  max_turns=MAX_TURNS, log_dir=a.out / "logs")
    plan = []
    for task in a.tasks.split(","):
        arms = list(ARMS)
        random.Random(f"{a.seed}:{task}").shuffle(arms)
        plan += [(task, arm) for arm in arms]
    (a.out / "plan.json").write_text(json.dumps({"seed": a.seed, "plan": plan, "host": host.version,
                                                 "run_cap_usd": RUN_CAP_USD, "wall_minutes": WALL_MINUTES,
                                                 "max_turns": MAX_TURNS, "job_cap_usd": JOB_CAP_USD}, indent=1))
    acc = budget.Accountant(job_cap_usd=JOB_CAP_USD, run_cap_usd=RUN_CAP_USD)
    lock, results = threading.Lock(), a.out / "results.jsonl"
    inflight = [0]

    def go(entry):
        task, arm = entry
        with lock:
            pending = acc.total + inflight[0] * RUN_CAP_USD
            if pending + RUN_CAP_USD > JOB_CAP_USD:
                print(f"skip {task} {arm}: budget", flush=True)
                return
            inflight[0] += 1
        row = None
        try:
            row = one(host, task, arm, a.af, a.out)
        except Exception as exc:  # noqa: BLE001 - a broken run is recorded, never silently dropped
            row = {"task": task, "arm": arm, "error": repr(exc)[:2000], "usd": None}
        finally:
            with lock:
                inflight[0] -= 1
                acc.charge(row.get("usd") if row else None)
                with results.open("a", encoding="utf-8") as sink:
                    sink.write(json.dumps(row, sort_keys=True) + "\n")
        print(f"{task} {arm}: S={row.get('S')} G={row.get('G')} arch={row.get('arch_pass')}/"
              f"{row.get('arch_applicable')} completed={row.get('completed')} usd={row.get('usd')} "
              f"err={row.get('error', '')[:120]} total={acc.total:.2f}", flush=True)

    with ThreadPoolExecutor(max_workers=a.workers) as pool:
        list(pool.map(go, plan))
    print(json.dumps({"charged_usd": round(acc.total, 2)}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
