"""C-skill S5 app chain pilot (design §17 C-skill S5 앱 체인 파일럿): the
private `lumi-app-chain` steps F1 → F2 → F3, three arms, one chain each —
estimation only, never a claim.

A chain is one arm working on its own result: step k starts from the same
arm's committed step k−1 tree (B0 for F1), with step k's task documents and
provided port files added as one commit. Every step is a new host session;
the chain continues past a failed step (pilot: per-step data for all three
steps; L is reported as computed). The architecture contract reaches the
arms as §17 S5 registers it (on: af attach to plan + work; native: the
host's skill location; off: none); the task statement's sentence naming the
contract file is removed for every arm. Scoring runs on a snapshot outside
the checkout after each step: `chain_score.py --step k` (S, H, R, B,
contamination scan of that step's transcripts) and `tools/arch-score`
(android profile, `--base` = the step's starting tree).

usage: python3 lumi_app_pilot.py <af binary> <out dir> [--steps F1,F2,F3] [--arms on,native,off] [--fixture]

`--fixture` is the dry run: no model; each step applies the reference
patch of that step (on: driven through the af run to verify green).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import random
import shutil
import subprocess
import sys
import tarfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, runner  # noqa: E402

LUMI = Path("/home/user/agent-flow-evals-private")
CHAIN = LUMI / "lumi-app-chain"
MODEL = "claude-opus-5-5"
# Per step: design lumi-app-chain §2.1 ($30, 2 h); the pilot job cap is §17's.
RUN_CAP_USD, WALL_MINUTES, MAX_TURNS, JOB_CAP_USD = 30.0, 120, 300, 150.0
STEPS, ARMS = ("F1", "F2", "F3"), ("on", "native", "off")
GRADLE_HOME = Path("/root/.gradle")  # carries the user-approved Maven mirror init script (§17 앱 환경)
TOOL_ENV = {"JAVA_HOME": "/usr/lib/jvm/java-21-openjdk-amd64", "ANDROID_HOME": "/opt/android-sdk",
            "ANDROID_SDK_ROOT": "/opt/android-sdk", "GRADLE_USER_HOME": str(GRADLE_HOME)}
SKILL_FRONT = ("---\nname: architecture\ndescription: Project architecture contract for this Android app "
               "(Clean Architecture over the existing core/domain, core/data and feature modules). Use in design, "
               "implementation, architecture review, and code review of any source in this app. The same contract "
               "applies to every participant.\n---\n\n")
GATES = ("gates:\n"
         "  - id: build\n    command: [\"./gradlew\", \"--console=plain\", \":core:domain:chat:assembleDebug\", "
         "\":core:data:chat:assembleDebug\", \":feature:chat:presentation:assembleDebug\"]\n"
         "    required: true\n    timeout_s: 1800\n"
         "  - id: test\n    command: [\"./gradlew\", \"--console=plain\", \":core:domain:chat:test\", "
         "\":core:data:chat:test\", \":feature:chat:presentation:testDebugUnitTest\"]\n"
         "    required: true\n    timeout_s: 1800\n")


def git(cwd: Path, *args: str, home: Path) -> str:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
    return subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True).stdout.strip()


def case(step: str) -> dict:
    return json.loads((CHAIN / "steps" / step / "case.json").read_text(encoding="utf-8"))


def skill_key(step: str) -> str:
    return f"task/chain/{step}/architecture.md"


def skill_bytes() -> bytes:
    """The same bytes for on and native in every step (the contract is identical across F1–F3)."""
    bodies = {(CHAIN / "steps" / s / case(s)["files"][skill_key(s)]).read_bytes() for s in STEPS}
    if len(bodies) != 1:
        raise ValueError("the architecture contract differs between steps; update the pilot")
    return SKILL_FRONT.encode("utf-8") + bodies.pop()


def task_text(step: str) -> str:
    c = case(step)
    sentence = f"Follow the architecture in {skill_key(step)} (the same for every participant)."
    if sentence not in c["task"]:
        raise ValueError(f"{step}: the skill sentence moved; update the pilot")
    return c["task"].replace(sentence, "").strip() + "\n\n" + c["bare_note"]


def profile_yaml() -> str:
    return "id: lumi-app\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\n" + GATES


def seed(arm: str, root: Path, af_bin: Path) -> tuple[Path, Path]:
    """B0 checkout + the arm's one-time install (once per chain)."""
    c = case("F1")
    home, repo = root / "home", root / "repo"
    home.mkdir(parents=True)
    git(root, "clone", "-q", str(CHAIN / "b0.bundle"), str(repo), home=home)
    git(repo, "checkout", "-q", "-B", "main", c["seed"]["commit"], home=home)
    git(repo, "config", "user.name", runner.IDENTITY[0], home=home)
    git(repo, "config", "user.email", runner.IDENTITY[1], home=home)
    (repo / "local.properties").write_text(f"sdk.dir={TOOL_ENV['ANDROID_HOME']}\n", encoding="utf-8")  # gitignored
    if arm == "native":
        target = repo / ".claude" / "skills" / "architecture" / "SKILL.md"
        target.parent.mkdir(parents=True)
        target.write_bytes(skill_bytes())
    elif arm == "on":
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
        subprocess.run([str(af_bin), "install"], cwd=repo, env=env, capture_output=True, text=True, check=True)
        local = repo / ".agent-flow" / "local-skills" / "architecture"
        local.mkdir(parents=True)
        (local / "SKILL.md").write_bytes(skill_bytes())
        (repo / ".agent-flow" / "skills.local.yaml").write_text(
            "skills:\n  - name: architecture\n    source: path\n    path: .agent-flow/local-skills/architecture\n"
            "attach:\n  core-stage1@1:\n    plan: [architecture]\n    work: [architecture]\n", encoding="utf-8")
        (repo / ".agent-flow" / "profiles").mkdir(parents=True, exist_ok=True)
        (repo / ".agent-flow" / "profiles" / "lumi-app.yaml").write_text(profile_yaml(), encoding="utf-8")
    return home, repo


def add_step_files(step: str, repo: Path, home: Path) -> str:
    """Step k's documents and provided ports as one commit on main; returns the base sha.
    A provided path that already exists with other bytes is a harness error (design §1.0)."""
    c = case(step)
    for dest, src in c["files"].items():
        if dest == skill_key(step):
            continue  # the arm decides where the contract goes (§17 S5)
        data = (CHAIN / "steps" / step / src).read_bytes()
        target = repo / dest
        if target.exists() and target.read_bytes() != data:
            raise RuntimeError(f"harness-error: {step} provided file {dest} already exists with other content")
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    git(repo, "add", "-A", home=home)  # B0 ignores .claude/ and .agent-flow/
    git(repo, "commit", "-q", "-m", f"base-{step}: task documents", home=home)
    return git(repo, "rev-parse", "HEAD", home=home)


def start_af(step: str, repo: Path, home: Path, root: Path) -> dict:
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    spec = root / f"spec-{step}.md"
    spec.write_text("- S1: the task statement is met (verify: manual)\n", encoding="utf-8")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--profile", "lumi-app",
                              "--spec", str(spec)], cwd=repo, env=env, capture_output=True, text=True)
    if started.returncode != 0:
        raise RuntimeError(f"af start failed: {started.stdout} {started.stderr}")
    body = json.loads(started.stdout.splitlines()[0])
    return {"run": body["run"], "ws": body["ws"]["path"], "af": str(binary), "leader": str(repo)}


def end_af(facts: dict, home: Path, completed: bool) -> None:
    """The next step needs a fresh run; an unfinished one is aborted (its ledger stays)."""
    if completed:
        return
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    subprocess.run([facts["af"], "abort", "--run", facts["run"]], cwd=facts["leader"], env=env,
                   capture_output=True, text=True)


def snapshot(checkout: Path, home: Path, rev: str, into: Path) -> Path:
    """A committed tree only (what a build would ship), outside the checkout."""
    into.mkdir(parents=True)
    archive = into.parent / f"{into.name}.tar"
    git(checkout, "archive", "--format=tar", "-o", str(archive), rev, home=home)
    with tarfile.open(archive) as tar:
        tar.extractall(into, filter="data")
    archive.unlink()
    return into


def tree_sha256(tree: Path) -> str:
    digest = hashlib.sha256()
    for path in sorted(p for p in tree.rglob("*") if p.is_file()):
        digest.update(path.relative_to(tree).as_posix().encode() + b"\0" + path.read_bytes())
    return digest.hexdigest()


def score(step: str, tree: Path, transcripts: Path, out: Path) -> dict:
    env = {"PATH": f"{TOOL_ENV['JAVA_HOME']}/bin:/usr/bin:/bin", "HOME": str(out / "score-home"),
           "PYTHONDONTWRITEBYTECODE": "1", **TOOL_ENV}
    (out / "score-home").mkdir(parents=True, exist_ok=True)
    result_path = out / "score.json"
    done = subprocess.run([sys.executable, "-I", "-B", str(CHAIN / "scorer" / "chain_score.py"), "--step",
                           step[1:], "--build", str(tree), "--scan", str(transcripts), "--output", str(result_path)],
                          env=env, capture_output=True, text=True, timeout=7200)
    (out / "score.log").write_text(done.stdout + done.stderr, encoding="utf-8")
    return json.loads(result_path.read_text()) if result_path.is_file() else {"error": done.stderr[-2000:]}


def arch(step: str, tree: Path, base: Path, out: Path) -> dict:
    judge_home = out / "judge-home"
    judge_home.mkdir(parents=True, exist_ok=True)
    arch_path = out / "arch.json"
    done = subprocess.run([sys.executable, "-B", str(LUMI / "tools" / "arch-score" / "arch_score.py"), "score",
                           "--profile", "android", str(tree), "--base", str(base),
                           "--case", str(CHAIN / "steps" / step / "case.json"), "--out", str(arch_path)],
                          env=claude_host.child_env(judge_home), cwd=out, capture_output=True, text=True, timeout=7200)
    (out / "arch.log").write_text(done.stdout + done.stderr, encoding="utf-8")
    return json.loads(arch_path.read_text()) if arch_path.is_file() else {"error": done.stderr[-2000:]}


class ReferenceFixture:
    """The dry run's scripted agent: applies the step's reference patches and commits
    (on: plan, work, continue through the af run, as the Stage P fixture does)."""

    version = "fixture"

    def run(self, step: str, arm: str, home: Path, checkout: Path, facts: dict) -> dict:
        if arm == "on":
            runner.FixtureHost({})._drive_af(facts, home, checkout)
        ref = CHAIN / "steps" / step / "reference"
        for patch in ("reference.patch", "reference-tests.patch"):
            git(checkout, "apply", "--exclude=task/*", str(ref / patch), home=home)
        git(checkout, "add", "-A", home=home)
        git(checkout, "commit", "-q", "-m", f"{step} reference", home=home)
        if arm == "on":
            runner.FixtureHost._af(facts, home, "continue", "--run", facts["run"])
        return {"usd": 0.0, "completed": True, "num_turns": 0, "subtype": "fixture", "model_observed": "fixture"}


def one_step(host, step: str, arm: str, home: Path, repo: Path, root: Path) -> dict:
    out = root / step
    out.mkdir(parents=True)
    base_sha = add_step_files(step, repo, home)
    facts: dict = start_af(step, repo, home, root) if arm == "on" else {}
    checkout = Path(facts["ws"]) if facts else repo
    started = time.monotonic()
    if isinstance(host, ReferenceFixture):
        observed = host.run(step, arm, home, checkout, facts)
    else:
        observed = host.run(f"lumi-app-chain-{step}", arm, home, checkout, "lumi-app", task_text=task_text(step),
                            facts=facts, max_turns=MAX_TURNS, log=f"{step}-{arm}")
    wall = time.monotonic() - started
    completed = runner.af_completed(facts, checkout, home) if arm == "on" else bool(observed.get("completed"))
    head = git(checkout, "rev-parse", "HEAD", home=home)
    tokens = claude_host.transcript_tokens(home) or observed.get("tokens")
    transcripts = out / "transcripts"
    projects = home / ".claude" / "projects"
    if projects.is_dir():
        shutil.move(str(projects), transcripts)  # this step's sessions only (scan + tokens per step)
    transcripts.mkdir(exist_ok=True)
    row = {"step": step, "arm": arm, "completed": completed, "usd": observed.get("usd"), "tokens": tokens,
           "turns": observed.get("num_turns"), "wall_s": round(wall, 1), "subtype": observed.get("subtype"),
           "model_observed": observed.get("model_observed"), "base_sha": base_sha, "head_sha": head}
    if arm == "on":
        led = runner.ledger(Path(facts["leader"]), facts["run"])
        row["af"] = {"render_submitted_scopes": sorted({r["payload"].get("scope", "full") for r in led
                                                        if r["type"] == "render.submitted"}),
                     "evidence_verify": [r["payload"]["result"] for r in led if r["type"] == "evidence.verify"]}
        end_af(facts, home, completed)
        if head != base_sha:
            git(repo, "merge", "-q", "--ff-only", head, home=home)  # the chain continues from this step's result
    # Grade the committed step result, then continue the chain from the same (pre-score) commit.
    tree = snapshot(repo, home, head, out / "graded" / "tree")
    base_tree = snapshot(repo, home, base_sha, out / "graded" / "base")
    row["artifact_sha256"] = tree_sha256(tree)
    scored = score(step, tree, transcripts, out / "graded")
    # The fixture skips the LLM judge (no model in the dry run).
    judged = {} if isinstance(host, ReferenceFixture) else arch(step, tree, base_tree, out / "graded")
    checklist = judged.get("checklist", {})
    row.update({"S": scored.get("S"), "H": scored.get("H"), "R": scored.get("R"), "B": scored.get("B"),
                "contaminated": (scored.get("scan") or {}).get("contaminated"), "score_error": scored.get("error"),
                "arch_pass": sum(1 for v in checklist.values() if v.get("verdict") == "pass"),
                "arch_applicable": sum(1 for v in checklist.values() if v.get("applicable", True)),
                "arch": {k: v.get("verdict") for k, v in checklist.items()}, "arch_error": judged.get("error")})
    if git(repo, "rev-parse", "HEAD", home=home) != head:
        raise RuntimeError("harness-error: the chain head moved during scoring")
    return row


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--steps", default=",".join(STEPS))
    ap.add_argument("--arms", default=",".join(ARMS))
    ap.add_argument("--seed", default="s5-app-pilot-2026-10-29")
    ap.add_argument("--fixture", action="store_true")
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    steps, arms = a.steps.split(","), a.arms.split(",")
    random.Random(a.seed).shuffle(arms)
    host = ReferenceFixture() if a.fixture else claude_host.ClaudeHost(
        MODEL, run_cap_usd=RUN_CAP_USD, wall_minutes=WALL_MINUTES, max_turns=MAX_TURNS, log_dir=a.out / "logs",
        extra_env={**TOOL_ENV, "PATH": f"{TOOL_ENV['JAVA_HOME']}/bin:/usr/bin:/bin"})
    (a.out / "plan.json").write_text(json.dumps({
        "seed": a.seed, "steps": steps, "arm_order": arms, "host": host.version, "run_cap_usd": RUN_CAP_USD,
        "wall_minutes": WALL_MINUTES, "max_turns": MAX_TURNS, "job_cap_usd": JOB_CAP_USD,
        "skill_sha256": hashlib.sha256(skill_bytes()).hexdigest(),
        "af_sha256": hashlib.sha256(a.af.read_bytes()).hexdigest()}, indent=1))
    acc = budget.Accountant(job_cap_usd=JOB_CAP_USD, run_cap_usd=RUN_CAP_USD)
    chains = {arm: seed(arm, a.out / "chains" / arm, a.af) for arm in arms}
    stopped: set[str] = set()
    results = a.out / "results.jsonl"
    # Step-major order: a budget stop truncates every chain at the same step.
    for step in steps:
        for arm in arms:
            if arm in stopped:
                continue
            if acc.total + RUN_CAP_USD > JOB_CAP_USD:
                print(f"stop {arm} at {step}: budget (censored)", flush=True)
                stopped.add(arm)
                continue
            home, repo = chains[arm]
            try:
                row = one_step(host, step, arm, home, repo, a.out / "chains" / arm)
            except Exception as exc:  # noqa: BLE001 - a broken step is recorded and ends that chain
                row = {"step": step, "arm": arm, "error": repr(exc)[:2000], "usd": None}
                stopped.add(arm)
            acc.charge(row.get("usd"))
            with results.open("a", encoding="utf-8") as sink:
                sink.write(json.dumps(row, sort_keys=True) + "\n")
            print(f"{step} {arm}: S={row.get('S')} H={row.get('H')} R={row.get('R')} B={row.get('B')} "
                  f"arch={row.get('arch_pass')}/{row.get('arch_applicable')} completed={row.get('completed')} "
                  f"usd={row.get('usd')} err={str(row.get('error', ''))[:160]} total={acc.total:.2f}", flush=True)
    print(json.dumps({"charged_usd": round(acc.total, 2)}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
