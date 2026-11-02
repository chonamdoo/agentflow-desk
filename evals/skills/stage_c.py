"""Stage C (confirmation) driver of C-skill (design §17 Stage C v2 확증
사전등록, 2026-10-30): the sealed v2 plan (private evals repo,
`CSKILL_SEALED_ROOT`) from `meta.json` only, three arms per task in a
recorded random order, the on arm started with `af start --harness` and
complete at `run.done` (verify green ∧ two independent reviewer approvals
∧ spec_check; the harness `finalize` — one `af continue` — is a residual
check), its cost including its reviewers. Budget (sealed account): job
$700, run $8·45 min, stop at 90%, in-flight runs reserve their cap, a null
usd is charged the run cap; resumable from the results file.

usage: python3 stage_c.py <af binary> <out dir> --pins PINS.json [--treatment-pins treatment_pins.json]
       --codex <codex CLI> [--claude <claude CLI>] [--codex-home DIR] [--workers N] [--seed S]
       [--job-cap USD] [--limit N] [--fixture] [--split sealed|dev] [--arms on,native,off] [--per-stratum N]

Pins (§17 Stage C v2 2·6·8; any mismatch at start is rc 2 and no run):
`PINS.json` = the registered values {af_sha256, corpus_sha256,
sealed_commit, seed, host: {version, binary_sha256}, reviewers: {claude,
codex}, analysis_digest, analysis_files} (sha256 of each CLI and analysis
file); the sealed split reads the committed `stage_c_v2_pins.json` unless
`--pins` names another file. The af binary's sha256 is checked again
before every on-arm `af install`. `--treatment-pins` (the fixture dry run's
`treatment_pins.json`) pins each task's treatment digest; the kit digest is
recorded by the first on run (`kit_pin.json`) and compared on every later
one; a run whose principal is not `harness`, whose install lacks the
stop-gate or carries `UserPromptSubmit`, or whose kit records other
reviewer CLIs than the pins is drift.

`--fixture` is the dry run (model calls: none): every arm applies the
task's reference solution, the on arm through the af run, its reviewers
are the stub CLIs of `harness/stub_reviewer.py` (never the real ones), and
it writes `treatment_pins.json` (each task's on-arm treatment digest) and
`fixture_check.json` (rc 1 unless every on run reached `run.done`).

A smoke (`--split dev --arms on --per-stratum 2`) checks that on runs reach
`done` after a product change; it draws no verdict and spends no sealed task.
"""

from __future__ import annotations

import argparse
import json
import os
import random
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from dataclasses import asdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from harness import budget, claude_host, corpus, manifest, oracle, runner, stub_reviewer  # noqa: E402
from stage_p import HOST_VERSION, MODEL, Reserving  # noqa: E402

SPLIT = "sealed"
JOB_CAP_USD, RUN_CAP_USD, WALL_MINUTES = 700.0, 8.0, 45  # §17 Stage C v2 7 (sealed account)
SEED_PREFIX = "stage-c-v2-"                               # + the freeze date (§17 Stage C v2 8)
# §17 Stage C v2 6: the registered pins, committed so that any checkout (a
# cloud container included) runs against the same record — the sealed split
# reads it unless `--pins` names another file.
REGISTERED_PINS = Path(__file__).resolve().parent / "stage_c_v2_pins.json"
PRINCIPAL = "harness"
HARNESS_RETRIES = 1                                       # a harness exception is re-run once (§17 v2 8)
FIXTURE_HOST = {"host": {"version": runner.FixtureHost.version, "binary_sha256": "0" * 64},
                "model": {"requested": "fixture"}}


def schedule(seed: str, arms_kept: tuple[str, ...] = runner.ARMS,
             per_stratum: int | None = None) -> list[tuple[str, str, str]]:
    """The run order; a smoke (`--per-stratum`) takes a seeded sample of each
    stratum and may keep only some arms (no verdict is drawn from it)."""
    entries = corpus.plan(SPLIT)
    if per_stratum is not None:
        kept = []
        for stratum in sorted({s for _, s in entries}):
            pool = [e for e in entries if e[1] == stratum]
            random.Random(f"{seed}:{stratum}").shuffle(pool)
            kept += sorted(pool[:per_stratum])
        entries = kept
    out = []
    for task, stratum in entries:
        arms = list(runner.ARMS)
        random.Random(f"{seed}:{task}:{stratum}").shuffle(arms)
        out += [(task, stratum, arm) for arm in arms if arm in arms_kept]
    return out


class KitPin:
    """§17 Stage C v2 2: the first on run records the kit digest
    (`kit_pin.json`, kept across resumes); a later on run with another
    digest is drift."""

    def __init__(self, path: Path):
        self.path, self.lock = path, threading.Lock()
        self.value = json.loads(path.read_text(encoding="utf-8"))["kit_digest"] if path.is_file() else None

    def observe(self, digest: str | None) -> bool:
        """True when `digest` matches the pin (recording it when none is yet)."""
        with self.lock:
            if self.value is None and digest is not None:
                self.value = digest
                self.path.write_text(json.dumps({"kit_digest": digest}) + "\n", encoding="utf-8")
            return digest is not None and digest == self.value


def startup_problems(a, registered: dict | None, af_sha: str) -> list[str]:
    """Every registered pin that does not hold before the first run."""
    problems = []
    if registered is None:
        return [] if SPLIT == "dev" else ["--pins is required for the sealed split"]
    if registered.get("af_sha256") != af_sha:
        problems.append(f"af {a.af}: sha256 {af_sha} is not the registered {registered.get('af_sha256')}")
    if SPLIT == "sealed":
        problems += corpus.check_sealed(oracle.root("sealed"), registered)
    if SPLIT == "sealed" and not a.fixture:
        # §17 v2 6: the analysis code is the registered one (the record a
        # local tag message used to carry; a cloud checkout has no tag).
        here = Path(__file__).resolve().parent
        files, digest = manifest.analysis_files(here), manifest.analysis_digest(here / "harness")
        if registered.get("analysis_digest") != digest:
            changed = sorted(k for k, v in files.items() if (registered.get("analysis_files") or {}).get(k) != v)
            problems.append(f"analysis_digest: {digest} is not the registered {registered.get('analysis_digest')} "
                            f"(changed: {', '.join(changed) or 'none listed'})")
    return problems


def host_problems(host, a, registered: dict | None) -> list[str]:
    """The real host and reviewer CLIs against their pins (§17 v2 8: Claude
    reviewer = the host's own binary; Codex = the registered vendor copy)."""
    problems = []
    if host.version != HOST_VERSION:
        problems.append(f"host {host.version} is not the pinned {HOST_VERSION}")
    host_sha = claude_host.binary_sha256(host.binary)
    reviewers = {k: claude_host.binary_sha256(v) for k, v in runner.STAGE.reviewers.items()}
    if registered is None:
        return problems
    pinned_host = registered.get("host") or {}
    if pinned_host.get("version") not in (None, host.version) or pinned_host.get("binary_sha256") != host_sha:
        problems.append(f"host binary {host_sha} is not the registered {pinned_host.get('binary_sha256')}")
    if reviewers.get("claude") != host_sha:
        problems.append("the Claude reviewer is not the host's own binary")
    for name, sha in reviewers.items():
        if (registered.get("reviewers") or {}).get(name) != sha:
            problems.append(f"reviewer {name}: sha256 {sha} is not the registered "
                            f"{(registered.get('reviewers') or {}).get(name)}")
    return problems


def load_json(path: Path | None) -> dict | None:
    return json.loads(path.read_text(encoding="utf-8")) if path else None


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("af", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--pins", type=Path, default=None)
    ap.add_argument("--treatment-pins", type=Path, default=None)
    ap.add_argument("--claude", default="/opt/claude-code/bin/claude")
    ap.add_argument("--codex", default=None)
    ap.add_argument("--codex-home", default=str(Path.home() / ".codex"))
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--seed", default=None)
    ap.add_argument("--job-cap", type=float, default=JOB_CAP_USD)
    ap.add_argument("--limit", type=int, default=None)
    ap.add_argument("--fixture", action="store_true")
    ap.add_argument("--split", choices=["sealed", "dev"], default="sealed")
    ap.add_argument("--arms", default=",".join(runner.ARMS))
    ap.add_argument("--per-stratum", type=int, default=None)
    ap.add_argument("--retain", type=Path, default=None,
                    help="private directory that keeps every on run's `af export` tar and leader git bundle "
                         "(§17 Stage C v2 8 산출물 보존 — the post-Stage-C P1 reviewer bench reads it); "
                         "required on the sealed split")
    a = ap.parse_args()
    global SPLIT
    SPLIT = a.split
    arms_kept = tuple(x for x in a.arms.split(",") if x in runner.ARMS)
    if SPLIT == "sealed" and not os.environ.get(oracle.SEALED_ENV):
        print(f"{oracle.SEALED_ENV} must name the sealed corpus root", file=sys.stderr)
        return 2
    if not a.fixture and not a.codex:
        ap.error("--codex is required (except with --fixture)")
    if SPLIT == "sealed" and not a.fixture and a.retain is None:
        ap.error("--retain is required on the sealed split (§17 Stage C v2 8: the run artefacts are gone with "
                 "the workspace otherwise)")
    if a.pins is None and SPLIT == "sealed" and not a.fixture:
        a.pins = REGISTERED_PINS
    registered = load_json(a.pins)
    seed = a.seed or (registered or {}).get("seed") or (None if SPLIT == "sealed" else SEED_PREFIX + "dev")
    if seed is None or (SPLIT == "sealed" and not seed.startswith(SEED_PREFIX)):
        print(f"the seed must be registered as {SEED_PREFIX}<freeze date> (got {seed})", file=sys.stderr)
        return 2
    af_sha = runner.sha256_file(a.af)
    problems = startup_problems(a, registered, af_sha)
    a.out.mkdir(parents=True, exist_ok=True)
    if a.fixture:
        # The dry run never touches the real reviewer CLIs, not even for `--version`.
        stubs = stub_reviewer.write(a.out / "stub-reviewers")
        runner.STAGE = runner.StageConfig(reviewers=stubs, spec_verifier="test cskill_gate", completion="done",
                                          env={"CODEX_HOME": str(a.out / "stub-codex-home")})
        host = runner.FixtureHost({"on": "reference", "native": "reference", "off": "reference"})
        base_pins = {**FIXTURE_HOST, "treatment_digest": None}
        treatment = {}
    else:
        runner.STAGE = runner.StageConfig(reviewers={"claude": a.claude, "codex": a.codex},
                                          spec_verifier="test cskill_gate", completion="done",
                                          env={"CODEX_HOME": a.codex_home})
        host = claude_host.ClaudeHost(MODEL, run_cap_usd=RUN_CAP_USD, wall_minutes=WALL_MINUTES,
                                      log_dir=a.out / "logs", extra_env=runner.STAGE.env)
        problems += host_problems(host, a, registered)
        base_pins = {"host": {"version": HOST_VERSION, "binary_sha256": claude_host.binary_sha256(host.binary)},
                     "model": {"requested": MODEL}, "treatment_digest": None}
        treatment = load_json(a.treatment_pins) or {}
    plan_ = schedule(seed, arms_kept, a.per_stratum)
    if not a.fixture and SPLIT == "sealed":
        missing = sorted({t for t, _, arm in plan_ if arm == "on" and t not in treatment})
        if missing:
            problems.append(f"--treatment-pins has no pin for {len(missing)} planned task(s)")
    if problems:
        for p in problems:
            print(f"pin: {p}", file=sys.stderr)
        return 2
    base_pins.update(af_sha256=af_sha, principal=PRINCIPAL, install_shape=True)
    if not a.fixture and registered and registered.get("reviewers"):
        base_pins["reviewers"] = dict(registered["reviewers"])
    results_path, errors_path = a.out / "results.jsonl", a.out / "errors.jsonl"
    done, errors = set(), {}
    acc = budget.Accountant(job_cap_usd=a.job_cap, run_cap_usd=RUN_CAP_USD)
    if results_path.exists():
        for line in results_path.read_text(encoding="utf-8").splitlines():
            r = json.loads(line)
            acc.charge(r["usd"])  # every attempt's spend, provider errors included
            if not r.get("extra", {}).get("provider_error"):
                done.add((r["task"], r["stratum"], r["arm"]))
    if errors_path.exists():
        for line in errors_path.read_text(encoding="utf-8").splitlines():
            e = json.loads(line)
            key = (e["task"], e["stratum"], e["arm"])
            errors[key] = errors.get(key, 0) + 1
            acc.charge(None)  # a run that raised was charged its cap when it ended; so it is on resume
    # A harness exception is re-run once with the same code; a second one is a lost pair (§17 v2 8).
    todo = [e for e in plan_ if e not in done and errors.get(e, 0) <= HARNESS_RETRIES][: a.limit]
    kit = KitPin(a.out / "kit_pin.json")
    (a.out / "plan.json").write_text(json.dumps({
        "seed": seed, "split": SPLIT, "fixture": a.fixture, "schedule": plan_,
        "sealed_root": os.environ.get(oracle.SEALED_ENV),
        "retain": None if a.retain is None else str(a.retain.resolve()),
        "pins": {**base_pins, "registered": registered, "treatment_by_task": treatment or None,
                 "kit_digest": kit.value,
                 "reviewers_observed": {k: {"path": v, "sha256": claude_host.binary_sha256(v)}
                                        for k, v in runner.STAGE.reviewers.items()}},
        "budget": {"account": "sealed", "job_cap_usd": a.job_cap, "run_cap_usd": RUN_CAP_USD,
                   "wall_minutes": WALL_MINUTES, "stop_fraction": budget.STOP_FRACTION},
        "analysis_digest": manifest.analysis_digest(Path(__file__).resolve().parent / "harness"),
        "analysis_files": manifest.analysis_files(Path(__file__).resolve().parent),
        "af_sha256": af_sha}, indent=1), encoding="utf-8")
    gate, sink_lock, halted = Reserving(acc), threading.Lock(), threading.Event()

    def one(entry):
        task, stratum, arm = entry
        pins = {**base_pins, "treatment_digest": treatment.get(task)}
        for attempt in range(budget.MAX_PROVIDER_RETRIES + 1):
            if halted.is_set():
                return None
            if not gate.try_launch():
                # Never silent: a run the budget cannot reserve is named.
                print(f"skip {task} {stratum} {arm}: budget (in-flight runs reserve the run cap)", flush=True)
                return None
            result, spent = None, None  # a run that raised is charged its cap (it may have spent)
            try:
                result = runner.run_one(host, task, stratum, arm, split=SPLIT, af_bin=a.af, pins=pins,
                                        retain_dir=a.retain)
                spent = result.usd
            except runner.PinMismatch as exc:
                halted.set()  # §17 v2 2: rc 2, no further run (nothing was launched: nothing spent)
                spent = 0.0
                print(f"pin: {exc}", file=sys.stderr, flush=True)
                return None
            except Exception as exc:  # noqa: BLE001 - a broken run is recorded, never silently dropped
                with sink_lock, errors_path.open("a", encoding="utf-8") as sink:
                    sink.write(json.dumps({"task": task, "stratum": stratum, "arm": arm, "error": repr(exc)[:2000]}) + "\n")
                print(f"{task} {stratum} {arm}: error {exc!r}"[:300], flush=True)
                return None
            finally:
                gate.settle(spent)
            if arm == "on" and not kit.observe(result.extra.get("kit_digest")):
                result.drift.append("kit_digest")
            row = {**asdict(result), "attempt": attempt}
            with sink_lock, results_path.open("a", encoding="utf-8") as sink:
                sink.write(json.dumps(row, sort_keys=True) + "\n")
            print(f"{task} {stratum} {arm}#{attempt}: success={result.success} rules={sum(result.rules.values())}/"
                  f"{len(result.rules)} completed={result.completed} outcome={result.extra.get('outcome')} "
                  f"drift={result.drift} usd={result.usd} total={acc.total:.2f}", flush=True)
            if not result.extra.get("provider_error"):
                return result
        return None

    with ThreadPoolExecutor(max_workers=a.workers) as pool:
        finished = [r for r in pool.map(one, todo) if r is not None]
    if halted.is_set():
        return 2
    print(json.dumps({"account": "sealed", "charged_usd": round(acc.total, 2), "runs": len(done) + len(todo),
                      "stopped": not acc.can_launch()}))
    if a.fixture:
        return fixture_outputs(a.out, finished)
    return 0


def fixture_outputs(out: Path, results: list) -> int:
    """`treatment_pins.json` from the dry run's on arms, and the check that
    every on run reached `run.done` with the reference solution."""
    on = [r for r in results if r.arm == "on"]
    pins = {r.task: r.extra.get("treatment_digest") for r in sorted(on, key=lambda r: r.task)}
    check = {r.task: {"run_done": r.completed, "success": r.success, "drift": r.drift,
                      "reviews": (r.extra.get("af") or {}).get("review_verdicts")} for r in on}
    (out / "treatment_pins.json").write_text(json.dumps(pins, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    (out / "fixture_check.json").write_text(json.dumps(check, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    ok = bool(on) and all(v["run_done"] and v["success"] and not v["drift"] for v in check.values())
    print(json.dumps({"fixture": "ok" if ok else "failed", "on_runs": len(on),
                      "run_done": sum(v["run_done"] for v in check.values())}))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
