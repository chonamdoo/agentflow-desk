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
       [--stage-c --codex <codex CLI> [--codex-home DIR] --pins PINS.json --treatment-pins FILE --reps 3]
       [--stage-c --pin-treatment]

`--stage-c` (design §17 Stage C v2 확증 사전등록): every arm's repo carries
the harness gate `tools/cskill-gate.mjs` (Node's runner + the `cskill_gate`
JUnit case); the on arm pins the Claude and Codex reviewers, is started with
`af start --harness` (principal `harness`; the harness never answers a
decision), its spec item is `test cskill_gate`, its completion is `run.done`
after one harness `continue`, a run left waiting after it is
`waiting_user_decision` / `waiting_handoff` (`runner.outcome`), and its cost
includes the reviewers. The S5 account is its own: job $420, run $25·90
min·300 turns, stop at 90%, in-flight runs reserve their cap (§17 v2 7).
Pins (`PINS.json` = {af_sha256, host: {version, binary_sha256}, reviewers:
{claude, codex}}) are checked at start (rc 2) and per run (drift);
`--pin-treatment` is the model-free pin step: it prepares each task's on
arm with the stub reviewers and writes `treatment_pins.json`.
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

from harness import budget, claude_host, manifest, runner, stub_reviewer  # noqa: E402
from stage_p import Reserving  # noqa: E402

LUMI = Path("/home/user/agent-flow-evals-private")
NODE = "/opt/node22/bin/node"
MODEL = "claude-opus-5-5"
RUN_CAP_USD, WALL_MINUTES, MAX_TURNS, JOB_CAP_USD = 25.0, 90, 300, 150.0
S5_JOB_CAP_USD = 420.0  # §17 Stage C v2 7: the S5 web account, apart from the sealed one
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


GATE_FILE = "tools/cskill-gate.mjs"


def profile_yaml(stage_c: bool = False) -> str:
    command = f'["node", "{GATE_FILE}"]' if stage_c else '["node", "--test"]'
    return ("id: lumi\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\n"
            f"gates:\n  - id: test\n    command: {command}\n    required: true\n    timeout_s: 600\n")


def prepare(task: str, arm: str, root: Path, af_bin: Path, stage_c: bool = False,
            af_pin: str | None = None) -> tuple[Path, Path, dict]:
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
    if stage_c:  # the same harness gate in every arm (Stage C 실행 규약)
        (repo / "tools").mkdir(exist_ok=True)
        shutil.copyfile(Path(__file__).resolve().parent / "harness" / "assets" / "cskill-gate.mjs", repo / GATE_FILE)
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
    facts.update(runner.install_af(af_bin, repo, env, extra=["--toolchain", f"node={NODE}"], af_pin=af_pin))
    local = repo / ".agent-flow" / "local-skills" / "architecture"
    local.mkdir(parents=True)
    (local / "SKILL.md").write_bytes(skill)
    (repo / ".agent-flow" / "skills.local.yaml").write_text(
        "skills:\n  - name: architecture\n    source: path\n    path: .agent-flow/local-skills/architecture\n"
        "attach:\n  core-stage1@1:\n    plan: [architecture]\n    work: [architecture]\n", encoding="utf-8")
    (repo / ".agent-flow" / "profiles").mkdir(parents=True, exist_ok=True)
    (repo / ".agent-flow" / "profiles" / "lumi.yaml").write_text(profile_yaml(stage_c), encoding="utf-8")
    spec = root / "spec.md"
    spec.write_text(f"- S1: the task statement is met (verify: {runner.STAGE.spec_verifier})\n", encoding="utf-8")
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    # §17 Stage C v2 3·8: the Stage C on arm pins the harness principal.
    harness = ["--harness"] if stage_c else []
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--profile", "lumi",
                              "--spec", str(spec), *harness], cwd=repo, env=env, capture_output=True, text=True)
    facts.update(runner.started_facts(repo, started, binary))
    return home, Path(facts["ws"]), facts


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


def one(host, task: str, arm: str, af_bin: Path, out: Path, rep: int = 0, stage_c: bool = False,
        pins: dict | None = None, attempt: int = 0) -> dict:
    root = out / "runs" / (f"{task}-{arm}" if not stage_c else f"{task}-{arm}-r{rep}")
    if attempt:
        root = root.with_name(f"{root.name}-a{attempt}")
    home, checkout, facts = prepare(task, arm, root, af_bin, stage_c, af_pin=(pins or {}).get("af_sha256"))
    started = time.monotonic()
    observed = host.run(task, arm, home, checkout, "lumi", task_text=task_text(task), facts=facts,
                        max_turns=MAX_TURNS, log=f"{task}-{arm}")
    wall = time.monotonic() - started
    stage_extra: dict = {}
    if arm == "on" and stage_c:
        stage_extra["completed_in_session"] = runner.run_done(facts)
        stage_extra["finalize"] = runner.finalize(facts, home)
        completed = runner.run_done(facts)
        waiting = runner.outcome(stage_extra["finalize"])
        if waiting and not completed:
            stage_extra["outcome"] = waiting  # §35 17: neither complete nor a false completion
        stage_extra["reviewers"] = runner.reviewer_cost(facts)
        stage_extra["stop_gate_blocks"] = runner.stop_gate_blocks(home)
    elif arm == "on":
        completed = runner.af_completed(facts, checkout, home)
    else:
        completed = bool(observed["completed"])
    tree = snapshot(checkout, home, root / "graded" / "tree")
    scored = score(task, tree, home / ".claude" / "projects", root / "graded")
    judged = arch(tree, root / "graded")
    checklist = judged.get("checklist", {})
    usd, tokens = observed.get("usd"), claude_host.transcript_tokens(home) or observed.get("tokens")
    if "reviewers" in stage_extra:  # §17 Stage C: the on arm's cost includes its reviewers
        rv = stage_extra["reviewers"]
        usd = None if usd is None else usd + rv["usd"]
        tokens = None if tokens is None else tokens + rv["tokens"]
    row = {"task": task, "arm": arm, "rep": rep, "completed": completed, "usd": usd, "tokens": tokens,
           **stage_extra,
           "turns": observed.get("num_turns"), "wall_s": round(wall, 1),
           "subtype": observed.get("subtype"), "model_observed": observed.get("model_observed"),
           "S": scored.get("S"), "G": scored.get("G"), "API": scored.get("API"), "UI": scored.get("UI"),
           "V": scored.get("V"), "contaminated": (scored.get("scan") or {}).get("contaminated"),
           "arch_pass": sum(1 for v in checklist.values() if v.get("verdict") == "pass"),
           "arch_applicable": sum(1 for v in checklist.values() if v.get("applicable", True)),
           "arch": {k: v.get("verdict") for k, v in checklist.items()},
           "provider_error": bool(observed.get("provider_error")), "attempt": attempt}
    if arm == "on":
        led = runner.ledger(Path(facts["leader"]), facts["run"])
        row["af"] = {**runner.af_counts(facts, stage_extra.get("finalize")),
                     "render_submitted_scopes": sorted({r["payload"].get("scope", "full") for r in led
                                                        if r["type"] == "render.submitted"}),
                     "evidence_verify": [r["payload"]["result"] for r in led if r["type"] == "evidence.verify"]}
        row.update(principal=facts.get("principal"), install=facts.get("install"),
                   kit_digest=facts.get("kit_digest"), treatment_digest=facts.get("treatment_digest"))
    if pins:
        row["drift"] = manifest.drift(pins, {**observed, "treatment_digest": facts.get("treatment_digest"),
                                             "principal": facts.get("principal"),
                                             "install_ok": (facts.get("install") or {}).get("ok"),
                                             "kit_digest": facts.get("kit_digest"),
                                             "kit_providers": facts.get("kit_providers"),
                                             "af_sha256": facts.get("af_sha256")}, arm=arm)
    return row


def pin_treatment(af_bin: Path, out: Path, tasks: list[str]) -> dict[str, str]:
    """The model-free S5 treatment pin step: each task's on arm prepared
    with the stub reviewers (no host, no reviewer call) — the digest its own
    `bundle.pinned` carries."""
    runner.STAGE = runner.StageConfig(reviewers=stub_reviewer.write(out / "stub-reviewers"),
                                      spec_verifier="test cskill_gate", completion="done",
                                      env={"CODEX_HOME": str(out / "stub-codex-home")})
    pins = {}
    for task in tasks:
        with tempfile.TemporaryDirectory(prefix=f"lumi-pin-{task}-") as tmp:
            _, _, facts = prepare(task, "on", Path(tmp), af_bin, stage_c=True)
            pins[task] = facts["treatment_digest"]
    (out / "treatment_pins.json").write_text(json.dumps(pins, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    return pins


def start_problems(registered: dict, af_bin: Path, host) -> list[str]:
    """The S5 pins at start (§17 v2 2·8; rc 2 on any): af, host, and the
    reviewer CLIs (Claude = the host's own binary)."""
    problems = []
    af_sha = runner.sha256_file(af_bin)
    if registered.get("af_sha256") != af_sha:
        problems.append(f"af sha256 {af_sha} is not the registered {registered.get('af_sha256')}")
    host_sha = claude_host.binary_sha256(host.binary)
    if (registered.get("host") or {}).get("binary_sha256") != host_sha or \
            (registered.get("host") or {}).get("version") not in (None, host.version):
        problems.append(f"host {host.version} {host_sha} is not the registered {registered.get('host')}")
    seen = {k: claude_host.binary_sha256(v) for k, v in runner.STAGE.reviewers.items()}
    if seen.get("claude") != host_sha:
        problems.append("the Claude reviewer is not the host's own binary")
    for name, sha in seen.items():
        if (registered.get("reviewers") or {}).get(name) != sha:
            problems.append(f"reviewer {name}: sha256 {sha} is not the registered "
                            f"{(registered.get('reviewers') or {}).get(name)}")
    return problems


def plan_entries(tasks: list[str], reps: int, seed: str, stage_c: bool) -> list[tuple[str, str, int]]:
    plan = []
    for task in tasks:
        for rep in range(reps):
            arms = list(ARMS)
            random.Random(f"{seed}:{task}:{rep}" if stage_c else f"{seed}:{task}").shuffle(arms)
            plan += [(task, arm, rep) for arm in arms]
    return plan


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--tasks", default="lumi-web,lumi-web-v1,lumi-web-L")
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--seed", default="s5-pilot-2026-10-29")
    ap.add_argument("--stage-c", action="store_true")
    ap.add_argument("--claude", default="/opt/claude-code/bin/claude")
    ap.add_argument("--codex", default=None)
    ap.add_argument("--codex-home", default=str(Path.home() / ".codex"))
    ap.add_argument("--reps", type=int, default=1)
    ap.add_argument("--job-cap", type=float, default=None)
    ap.add_argument("--pins", type=Path, default=None)
    ap.add_argument("--treatment-pins", type=Path, default=None)
    ap.add_argument("--pin-treatment", action="store_true")
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    tasks = a.tasks.split(",")
    if a.pin_treatment:
        print(json.dumps(pin_treatment(a.af, a.out, tasks), indent=1))
        return 0
    job_cap = a.job_cap if a.job_cap is not None else (S5_JOB_CAP_USD if a.stage_c else JOB_CAP_USD)
    pins = None
    if a.stage_c:
        if not a.codex:
            ap.error("--stage-c needs --codex")
        if not (a.pins and a.treatment_pins):
            ap.error("--stage-c needs --pins and --treatment-pins (§17 Stage C v2 2)")
        runner.STAGE = runner.StageConfig(reviewers={"claude": a.claude, "codex": a.codex},
                                          spec_verifier="test cskill_gate", completion="done",
                                          env={"CODEX_HOME": a.codex_home})
    host = claude_host.ClaudeHost(MODEL, run_cap_usd=RUN_CAP_USD, wall_minutes=WALL_MINUTES,
                                  max_turns=MAX_TURNS, log_dir=a.out / "logs", extra_env=runner.STAGE.env)
    treatment: dict = {}
    if a.stage_c:
        registered = json.loads(a.pins.read_text(encoding="utf-8"))
        treatment = json.loads(a.treatment_pins.read_text(encoding="utf-8"))
        problems = start_problems(registered, a.af, host)
        problems += [f"no treatment pin for {t}" for t in tasks if t not in treatment]
        if problems:
            for problem in problems:
                print(f"pin: {problem}", file=sys.stderr)
            return 2
        pins = {"host": {"version": host.version, "binary_sha256": claude_host.binary_sha256(host.binary)},
                "model": {"requested": MODEL}, "af_sha256": runner.sha256_file(a.af), "principal": "harness",
                "install_shape": True, "reviewers": dict(registered.get("reviewers") or {})}
    plan = plan_entries(tasks, a.reps, a.seed, a.stage_c)
    results = a.out / "results.jsonl"
    done, errors = set(), {}
    acc = budget.Accountant(job_cap_usd=job_cap, run_cap_usd=RUN_CAP_USD)
    if results.exists():  # resumable; every attempt's spend is charged again
        for line in results.read_text(encoding="utf-8").splitlines():
            r = json.loads(line)
            acc.charge(r.get("usd"))
            key = (r["task"], r["arm"], r.get("rep", 0))
            if r.get("error"):
                errors[key] = errors.get(key, 0) + 1
            elif not r.get("provider_error"):
                done.add(key)
    kit_pin = Path(a.out / "kit_pin.json")
    kit = {"value": json.loads(kit_pin.read_text())["kit_digest"] if kit_pin.is_file() else None}
    (a.out / "plan.json").write_text(json.dumps({
        "seed": a.seed, "plan": plan, "host": host.version, "stage_c": a.stage_c,
        "run_cap_usd": RUN_CAP_USD, "wall_minutes": WALL_MINUTES, "max_turns": MAX_TURNS,
        "budget": {"account": "s5" if a.stage_c else "pilot", "job_cap_usd": job_cap, "run_cap_usd": RUN_CAP_USD,
                   "stop_fraction": budget.STOP_FRACTION},
        "job_cap_usd": job_cap,
        "pins": None if pins is None else {**pins, "treatment_by_task": treatment, "kit_digest": kit["value"],
                                           "reviewers_observed": {k: {"path": v, "sha256": claude_host.binary_sha256(v)}
                                                                  for k, v in runner.STAGE.reviewers.items()}}},
        indent=1))
    lock, halted = threading.Lock(), threading.Event()
    gate = Reserving(acc)

    def write(row: dict) -> None:
        with lock, results.open("a", encoding="utf-8") as sink:
            sink.write(json.dumps(row, sort_keys=True) + "\n")

    def go(entry):
        task, arm, rep = entry
        run_pins = None if pins is None else {**pins, "treatment_digest": treatment.get(task)}
        for attempt in range(budget.MAX_PROVIDER_RETRIES + 1):
            if halted.is_set():
                return
            if not gate.try_launch():
                print(f"skip {task} {arm} r{rep}: budget (the S5 account's stop rule)", flush=True)
                return
            row = None
            try:
                row = one(host, task, arm, a.af, a.out, rep, a.stage_c, pins=run_pins, attempt=attempt)
            except runner.PinMismatch as exc:
                halted.set()  # §17 v2 2: rc 2, no further run
                row = {"task": task, "arm": arm, "rep": rep, "error": f"pin: {exc}", "usd": 0.0, "pin_mismatch": True}
            except Exception as exc:  # noqa: BLE001 - a broken run is recorded, never silently dropped
                row = {"task": task, "arm": arm, "rep": rep, "error": repr(exc)[:2000], "usd": None}
            finally:
                gate.settle(row.get("usd") if row else None)
            if arm == "on" and pins is not None and "error" not in row:
                with lock:  # §17 v2 2: the first on run records the kit digest
                    if kit["value"] is None and row.get("kit_digest"):
                        kit["value"] = row["kit_digest"]
                        kit_pin.write_text(json.dumps({"kit_digest": kit["value"]}) + "\n", encoding="utf-8")
                if row.get("kit_digest") != kit["value"]:
                    row.setdefault("drift", []).append("kit_digest")
            write(row)
            print(f"{task} {arm} r{rep}#{attempt}: S={row.get('S')} G={row.get('G')} arch={row.get('arch_pass')}/"
                  f"{row.get('arch_applicable')} completed={row.get('completed')} outcome={row.get('outcome')} "
                  f"usd={row.get('usd')} drift={row.get('drift')} err={row.get('error', '')[:120]} "
                  f"total={acc.total:.2f}", flush=True)
            if not row.get("provider_error"):
                return

    # A harness exception is re-run once with the same code; a second one is a lost pair (§17 v2 8).
    todo = [e for e in plan if e not in done and errors.get(e, 0) <= 1]
    with ThreadPoolExecutor(max_workers=a.workers) as pool:
        list(pool.map(go, todo))
    if halted.is_set():
        return 2
    print(json.dumps({"account": "s5" if a.stage_c else "pilot", "charged_usd": round(acc.total, 2),
                      "stopped": not acc.can_launch()}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
