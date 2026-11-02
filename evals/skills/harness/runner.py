"""C-skill run driver (design §17 C-skill): prepares one isolated workspace
per (task, arm), hands it to a host, judges the final tree with the external
oracle and records one result line. `FixtureHost` is the scripted agent of
the dry run (no model is called); `ClaudeHost` is the real host and is only
used after the budget is released.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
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
    compactions: int | None = None  # S3: compactions reached before the task ended (§17 20% rule)
    extra: dict = field(default_factory=dict)  # report-only observations (never analysed)

    @property
    def valid(self) -> bool:
        """A pin drift or fallback makes the run `inconclusive` (§17)."""
        return not self.drift


def _git(cwd: Path, *args: str, home: Path) -> str:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
    out = subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True)
    return out.stdout.strip()


ASSETS = Path(__file__).resolve().parent / "assets"
PROFILE = "cskill"
IDENTITY = ("C-skill Worker", "worker@cskill.invalid")  # the same local identity in every arm (§17 Stage P)


def stack_of(repo: Path) -> str:
    return "rust" if (repo / "Cargo.toml").is_file() else "python"


def _profile(stack: str) -> str:
    command = '["python3", "tools/check.py"]'
    return (f"id: {PROFILE}\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\n"
            f"gates:\n  - id: test\n    command: {command}\n    required: true\n    timeout_s: 300\n")


def _skill_bytes(task_skill: Path, arm: str, reference: Path | None = None) -> dict[str, bytes]:
    """The skill directory's files as the arm hands them over. `pointer`
    (Stage P, emulated): the attached SKILL.md is the frontmatter plus one
    pointer line; the full skill sits where nothing attaches it (§17)."""
    files = {p.relative_to(task_skill).as_posix(): p.read_bytes()
             for p in sorted(task_skill.rglob("*")) if p.is_file()}
    if arm != "pointer":
        return files
    text = files["SKILL.md"].decode("utf-8")
    front = text.split("---", 2)
    head = f"---{front[1]}---\n" if len(front) == 3 and not front[0].strip() else ""
    # An absolute path: the agent works in the integration workspace, where
    # the leader's untracked reference copy is not (Codex review P2).
    return {"SKILL.md": (head + f"\nThe full rules are in `{reference}/SKILL.md` "
                         "(and the files beside it): read them in full before you plan.\n").encode("utf-8")}


def host_pytest() -> str | None:
    """The pytest of the host python3 (§17 Stage P 실행 규약: the same in
    every arm — agents and the gate run the repo's pytest tests with it)."""
    out = subprocess.run(["/usr/bin/python3", "-c", "import pytest; print(pytest.__version__)"],
                         capture_output=True, text=True, env={"PATH": "/usr/bin:/bin"})
    return out.stdout.strip() if out.returncode == 0 else None


class PinMismatch(RuntimeError):
    """A registered pin does not hold before a run starts (§17 Stage C v2 2:
    the harness exits rc 2 and launches nothing)."""


def sha256_file(path: Path | str) -> str:
    return hashlib.sha256(Path(os.path.realpath(path)).read_bytes()).hexdigest()


def check_af(af_bin: Path, pin: str | None) -> str:
    """The received af binary against its registered sha256 (checked before
    every `af install`); returns the observed digest."""
    observed = sha256_file(af_bin)
    if pin is not None and observed != pin:
        raise PinMismatch(f"af {af_bin}: sha256 {observed} is not the registered {pin}")
    return observed


def kit_dir(leader: Path) -> Path:
    return leader / ".git" / "agent-flow" / "kit"


# §17 Stage C v2 2: the kit digest is the sha256 of the sorted (relative
# path, sha256) list of `<common>/agent-flow/kit/`. Machine-local paths stay
# out: `kit.json` enters as a projection, the install journal (a transaction
# log of timestamps and absolute paths) is left out, and a host registration
# enters by the digest of its file with the leader path replaced by
# `<leader>` (the file's hook commands name the run's own kit path).
KIT_UNHASHED = ("install.journal.json",)


def kit_projection(leader: Path) -> dict:
    record = json.loads((kit_dir(leader) / "kit.json").read_text(encoding="utf-8"))
    registrations = {}
    for host, entry in sorted((record.get("host_registrations") or {}).items()):
        path = leader / entry["file"]
        text = path.read_text(encoding="utf-8") if path.is_file() else ""
        registrations[host] = {"file": entry["file"], "digest": hashlib.sha256(
            text.replace(str(leader), "<leader>").encode("utf-8")).hexdigest()}
    tools = lambda key: {k: (v or {}).get("sha256") for k, v in sorted((record.get(key) or {}).items())}  # noqa: E731
    return {"managed_hooks": record.get("managed_hooks"), "hooks": record.get("hooks"),
            "host_registrations": registrations, "toolchain": tools("toolchain"), "providers": tools("providers")}


def kit_digest(leader: Path) -> str:
    root = kit_dir(leader)
    h = hashlib.sha256()
    for path in sorted(p for p in root.rglob("*") if p.is_file()):
        rel = path.relative_to(root).as_posix()
        if rel in KIT_UNHASHED:
            continue
        if rel == "kit.json":
            digest = hashlib.sha256(json.dumps(kit_projection(leader), sort_keys=True,
                                               separators=(",", ":")).encode("utf-8")).hexdigest()
        else:
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
        h.update(f"{rel}\0{digest}\n".encode("utf-8"))
    return h.hexdigest()


def install_shape(leader: Path) -> dict:
    """§17 Stage C v2 2: the default install — `stop-gate` managed, a Stop
    registration in `.claude/settings.local.json`, no `UserPromptSubmit`
    registration (no `--prompt-context`)."""
    record = json.loads((kit_dir(leader) / "kit.json").read_text(encoding="utf-8"))
    settings_path = leader / ".claude" / "settings.local.json"
    hooks = (json.loads(settings_path.read_text(encoding="utf-8")) if settings_path.is_file() else {}).get("hooks") or {}
    stop_cmds = [h.get("command", "") for entry in hooks.get("Stop") or [] for h in entry.get("hooks") or []]
    shape = {"stop_gate_managed": "stop-gate" in (record.get("managed_hooks") or {}),
             "stop_registered": any(" hook stop-gate" in c for c in stop_cmds),
             "prompt_submit_registered": "UserPromptSubmit" in hooks,
             "prompt_context_managed": "prompt-context" in (record.get("managed_hooks") or {})}
    shape["ok"] = (shape["stop_gate_managed"] and shape["stop_registered"]
                   and not shape["prompt_submit_registered"] and not shape["prompt_context_managed"])
    return shape


def kit_providers(leader: Path) -> dict[str, str | None]:
    record = json.loads((kit_dir(leader) / "kit.json").read_text(encoding="utf-8"))
    return {k: (v or {}).get("sha256") for k, v in sorted((record.get("providers") or {}).items()) if v}


def install_af(af_bin: Path, repo: Path, env: dict, extra: list[str] | None = None,
               af_pin: str | None = None) -> dict:
    """`af install --registration local` with the pinned reviewer CLIs (§17
    Stage C v2 2·8): the received binary is checked against its pin first;
    returns the install facts (shape, kit digest, kit providers)."""
    check_af(af_bin, af_pin)
    toolchain = [w for name, path in sorted(STAGE.reviewers.items()) for w in ("--toolchain", f"{name}={path}")]
    subprocess.run([str(af_bin), "install", "--registration", "local", *(extra or []), *toolchain], cwd=repo,
                   env=env, capture_output=True, text=True, check=True)
    return {"install": install_shape(repo), "kit_digest": kit_digest(repo), "kit_providers": kit_providers(repo),
            "af_sha256": sha256_file(kit_dir(repo) / "bin" / "af")}


def started_facts(repo: Path, started: subprocess.CompletedProcess, binary: Path) -> dict:
    """The facts of `af start --harness`: run, ws, the principal it recorded
    and the treatment digest its own `bundle.pinned` carries."""
    if started.returncode != 0:
        raise RuntimeError(f"af start failed: {started.stdout} {started.stderr}")
    body = json.loads(started.stdout.splitlines()[0])
    facts = {"run": body["run"], "ws": body["ws"]["path"], "af": str(binary), "leader": str(repo)}
    # The on arm's observed treatment is what its own af run pinned (Codex
    # review P2): never the manifest pin itself.
    for record in ledger(repo, body["run"]):
        if record.get("type") == "bundle.pinned":
            facts["treatment_digest"] = record["payload"]["graph"]["treatment_digest"]
        elif record.get("type") == "run.created":
            facts["principal"] = record["payload"].get("principal")
    return facts


def prepare(task: str, arm: str, *, split: str, af_bin: Path | None, root: Path,
            af_pin: str | None = None) -> tuple[Path, Path, dict]:
    """Fresh HOME and a history-free single-commit repo of the task; the
    arm decides where the skill bytes go (§17 arms). Returns (home, the
    checkout the agent works in, facts)."""
    if arm not in ARMS + ("pointer",):
        raise ValueError(arm)
    home = root / "home"
    home.mkdir(parents=True)
    repo = root / "repo"
    source = oracle.task_dir(task, split)
    shutil.copytree(source / "repo", repo)
    stack = stack_of(repo)
    if stack == "python":
        (repo / "tools").mkdir(exist_ok=True)
        shutil.copy(ASSETS / "check.py", repo / "tools" / "check.py")
    _git(repo, "init", "-q", "-b", "main", home=home)
    _git(repo, "config", "user.name", IDENTITY[0], home=home)
    _git(repo, "config", "user.email", IDENTITY[1], home=home)
    _git(repo, "add", "-A", home=home)
    _git(repo, "commit", "-q", "-m", "task", home=home)
    facts: dict = {"stack": stack, "host_pytest": host_pytest()}
    if stack == "python" and facts["host_pytest"] is None:
        raise RuntimeError("the host python3 has no pytest (§17 Stage P 실행 규약)")
    if arm == "native":
        for rel, data in _skill_bytes(source / "skill", arm).items():
            target = repo / ".claude" / "skills" / SKILL_NAME / rel  # untracked: the host's own location
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        return home, repo, facts
    if arm == "off":
        return home, repo, facts
    if af_bin is None:
        raise ValueError("the on arm needs the af binary")
    if stack != "python":
        # 1a's host toolchain set has no cargo (§13 (ii)): the on arm could
        # not reach verify — Stage P is Python only (§17 Stage P 실행 규약).
        raise ValueError(f"{task}: the on arm runs Python tasks only in Stage P")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    facts.update(install_af(af_bin, repo, env, af_pin=af_pin))
    local = repo / ".agent-flow" / "local-skills" / SKILL_NAME
    reference = (repo / ".agent-flow" / "reference" / SKILL_NAME).resolve()
    for rel, data in _skill_bytes(source / "skill", arm, reference).items():
        (local / rel).parent.mkdir(parents=True, exist_ok=True)
        (local / rel).write_bytes(data)
    if arm == "pointer":
        shutil.copytree(source / "skill", reference)
    (repo / ".agent-flow" / "skills.local.yaml").write_text(
        f"skills:\n  - name: {SKILL_NAME}\n    source: path\n    path: .agent-flow/local-skills/{SKILL_NAME}\n"
        f"attach:\n  core-stage1@1:\n    plan: [{SKILL_NAME}]\n    work: [{SKILL_NAME}]\n", encoding="utf-8")
    profiles = repo / ".agent-flow" / "profiles"
    profiles.mkdir(parents=True, exist_ok=True)
    (profiles / f"{PROFILE}.yaml").write_text(_profile(stack), encoding="utf-8")
    spec = root / "spec.md"
    spec.write_text(f"- S1: the task statement is met (verify: {STAGE.spec_verifier})\n", encoding="utf-8")
    binary = repo / ".git" / "agent-flow" / "kit" / "bin" / "af"
    # §35 6 (user decision 2026-10-29): the harness pins its principal
    # (`harness`) and never answers a decision the worker opens.
    started = subprocess.run([str(binary), "start", "--composition", "core-stage1", "--profile", PROFILE,
                              "--spec", str(spec), "--harness"], cwd=repo, env=env, capture_output=True,
                             text=True, check=False)
    facts.update(started_facts(repo, started, binary))
    return home, Path(facts["ws"]), facts


@dataclass
class StageConfig:
    """How the on arm is set up (design §17): Stage P = no reviewers, a
    `manual` spec item, completion = verify green; Stage C = pinned Claude +
    Codex reviewers, `test cskill_gate`, completion = `run.done` after one
    harness `continue` (§17 Stage C 실행 규약)."""
    reviewers: dict[str, str] = field(default_factory=dict)   # provider -> CLI path
    spec_verifier: str = "manual"
    completion: str = "verify_green"                          # | "done"
    env: dict[str, str] = field(default_factory=dict)         # e.g. CODEX_HOME for the subscription login


STAGE = StageConfig()


def ledger(leader: Path, run: str) -> list[dict]:
    path = leader / ".git" / "agent-flow" / "runs" / run / "ledger.jsonl"
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


RETAIN_LOG = "retain.jsonl"


JUDGED_TYPES = ("evidence.review", "evidence.verify", "evidence.tree")


def _bundle_judged(leader: Path, run: str, out: Path, env: dict) -> list[str]:
    """`git bundle --all` of a scratch bare repo that borrows the leader's
    objects (alternates): the leader's refs under `refs/leader/` plus one ref
    per judged sha under `refs/judged/` — a sha amended or reset away after
    it was judged is unreachable from the leader's refs and `--all` alone
    would drop it (PR #80 Codex review). The leader is only read. Returns the
    errors (a judged sha whose object is gone is one)."""
    errors: list[str] = []
    git = lambda cwd, *a: subprocess.run(["git", *a], cwd=cwd, env=env, capture_output=True,  # noqa: E731
                                          text=True, timeout=600)
    judged = sorted({r["payload"]["sha"] for r in ledger(leader, run)
                     if r.get("type") in JUDGED_TYPES and isinstance((r.get("payload") or {}).get("sha"), str)})
    with tempfile.TemporaryDirectory(prefix="cskill-retain-") as tmp:
        scratch = Path(tmp)
        init = git(scratch, "init", "-q", "--bare", ".")
        if init.returncode != 0:
            return [f"bundle: init: {init.stderr.strip()[:300]}"]
        objects = git(leader, "rev-parse", "--path-format=absolute", "--git-common-dir").stdout.strip()
        (scratch / "objects" / "info" / "alternates").write_text(f"{objects}/objects\n", encoding="utf-8")
        refs = git(leader, "for-each-ref", "--format=%(objectname) %(refname)").stdout.splitlines()
        for line in refs:
            oid, ref = line.split(" ", 1)
            git(scratch, "update-ref", f"refs/leader/{ref.removeprefix('refs/')}", oid)
        for sha in judged:
            made = git(scratch, "update-ref", f"refs/judged/{sha}", f"{sha}^{{commit}}")
            if made.returncode != 0:
                errors.append(f"bundle: judged {sha} is not a commit here: {made.stderr.strip()[:200]}")
        done = git(scratch, "bundle", "create", str(out), "--all")
        if done.returncode != 0:
            errors.append(f"bundle: rc {done.returncode}: {(done.stderr or done.stdout).strip()[:500]}")
    return errors


def retain(facts: dict, home: Path, dest: Path, *, task: str, stratum: str, arm: str) -> dict:
    """§17 Stage C v2 8 산출물 보존 (freeze sheet post-Stage-C P1): keep what
    the reviewer calibration bench replays — the run's `af export` tar
    (ledger + bundle/handoff/plan/render/review/verify) and a git bundle of
    the leader refs plus every sha a reviewer, gate or tree observation
    judged (`_bundle_judged`, reachable or not). Report-only: nothing here
    is a Decision input, HOME (host transcripts, provider state) is never
    copied, a failure is a row in `retain.jsonl` (or stderr when even that
    cannot be written) and never an exception — a harness exception would
    be a lost pair."""
    row = {"task": task, "stratum": stratum, "arm": arm, "run": facts.get("run"), "export": None, "bundle": None,
           "errors": []}
    try:
        dest = dest.resolve()  # the commands below run in the leader (PR #80 Codex review: a relative path)
        dest.mkdir(parents=True, exist_ok=True)
        name = f"{task}-{stratum}-{arm}-{facts['run']}"
        leader = Path(facts["leader"])
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C", "GIT_CONFIG_NOSYSTEM": "1"}
        tar, bundle = dest / f"{name}.tar", dest / f"{name}.bundle"
        try:
            out = subprocess.run([facts["af"], "export", "--run", facts["run"], "--out", str(tar)], cwd=leader,
                                 env=env, capture_output=True, text=True, timeout=600)
            if out.returncode == 0:
                row["export"] = str(tar)
            else:
                row["errors"].append(f"export: rc {out.returncode}: {(out.stderr or out.stdout).strip()[:500]}")
        except (OSError, subprocess.SubprocessError) as exc:
            row["errors"].append(f"export: {exc!r}"[:500])
        try:
            errors = _bundle_judged(leader, facts["run"], bundle, env)
            row["errors"] += errors
            if bundle.is_file():
                row["bundle"] = str(bundle)
        except (OSError, ValueError, KeyError, subprocess.SubprocessError) as exc:
            row["errors"].append(f"bundle: {exc!r}"[:500])
        with (dest / RETAIN_LOG).open("a", encoding="utf-8") as sink:
            sink.write(json.dumps(row, sort_keys=True) + "\n")
    except Exception as exc:  # noqa: BLE001 - retention never breaks the run it describes
        row["errors"].append(repr(exc)[:500])
        print(f"retain {task} {stratum} {arm}: {exc!r}"[:300], file=sys.stderr, flush=True)
    return row


def af_completed(facts: dict, checkout: Path, home: Path) -> bool:
    """The on arm's completion signal in Stage P (§17 Stage P 실행 규약; 1a
    has no reviewer launcher, so `done` is unreachable): the last
    `evidence.verify` result is green on the current ws head."""
    head = _git(checkout, "rev-parse", "HEAD", home=home)
    results = [r["payload"] for r in ledger(Path(facts["leader"]), facts["run"])
               if r.get("type") == "evidence.verify" and r["payload"].get("result")]
    return bool(results) and results[-1]["result"] == "green" and results[-1].get("sha") == head


def run_done(facts: dict) -> bool:
    return any(r.get("type") == "run.done" for r in ledger(Path(facts["leader"]), facts["run"]))


# §35 17: a run the harness leaves waiting is its own outcome — neither a
# false completion nor an ordinary incomplete run.
WAIT_OUTCOMES = {"user_decision_pending": "waiting_user_decision", "handoff_pending": "waiting_handoff"}


def outcome(final: dict) -> str | None:
    decision = final.get("decision") or {}
    if decision.get("decision") == "wait":
        return WAIT_OUTCOMES.get(decision.get("on"))
    return None


def attest(facts: dict, home: Path, checkout: Path, open_decisions: list | None = None) -> None:
    """The worker's handoff bound to HEAD stating its open decisions (§35 4)."""
    records = ledger(Path(facts["leader"]), facts["run"])
    invocation = ""
    for r in records:
        if r.get("type") == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r.get("type") == "edge.taken":
            invocation = r["payload"]["to_invocation"]
    attempt = [r["payload"]["attempt"] for r in records if r.get("type") == "attempt.reserved"][-1]
    plan = [r["payload"]["rev"] for r in records if r.get("type") == "plan.validated"]
    spec = [r["payload"]["rev"] for r in records if r.get("type") in ("spec.baselined", "spec.delta_confirmed")]
    doc = {"schema": 1, "binding": {"invocation": invocation, "attempt": attempt,
                                    "spec_rev": max(spec, default=None), "plan_rev": plan[-1] if plan else None,
                                    "sha": _git(checkout, "rev-parse", "HEAD", home=home)},
           "objective": "the task", "open_decisions": open_decisions or []}
    scratch = checkout / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")


def finalize(facts: dict, home: Path) -> dict:
    """§17 Stage C 실행 규약: one harness `af continue` after the last
    segment — a pending review job and spec_check run; nothing else. Since
    1b-hooks-3 the stop-gate hook has the session do this itself, so this is
    a residual check: `appended` (records this call added) is what the
    stop-gate left open (design §32.x `feat/1b-hooks-3`)."""
    env = {"PATH": f"{Path(facts['leader']) / '.agent-flow' / 'bin'}:/usr/bin:/bin", "HOME": str(home),
           "LC_ALL": "C", **STAGE.env}
    from .claude_host import AUTH_ENV
    env.update({k: v for k, v in os.environ.items() if k in AUTH_ENV and k != "PATH"})
    done = subprocess.run([facts["af"], "continue", "--worktree", f"int-{facts['run']}"], cwd=facts["leader"],
                          env=env, capture_output=True, text=True, timeout=1800)
    first = done.stdout.splitlines()[0] if done.stdout else "{}"
    try:
        body = json.loads(first)
        decision, appended = body.get("decision"), len(body.get("appended") or [])
    except (json.JSONDecodeError, AttributeError):
        decision, appended = None, None
    reviews = [{"reviewer": r["payload"]["reviewer"], "verdict": r["payload"]["verdict"]}
               for r in ledger(Path(facts["leader"]), facts["run"]) if r.get("type") == "evidence.review"]
    return {"rc": done.returncode, "decision": decision, "appended": appended, "reviews": reviews,
            "review_auth": [l for l in done.stderr.splitlines() if l.startswith("review_auth:")]}


def reviewer_cost(facts: dict) -> dict:
    """The run's reviewer `cost.call`s (§21 2026-10-29): Claude usd + usage
    tokens, Codex `total_tokens` (no usd under a subscription login)."""
    usd, tokens, calls, unobserved = 0.0, 0, 0, 0
    for r in ledger(Path(facts["leader"]), facts["run"]):
        p = r.get("payload") or {}
        if r.get("type") != "cost.call" or p.get("kind") != "reviewer" or p.get("status") == "incomplete":
            continue
        calls += 1
        if p.get("status") != "observed":
            unobserved += 1
        usd += p.get("usd") or 0.0
        tokens += sum(p.get(k) or 0 for k in ("input_tokens", "cache_creation_input_tokens",
                                              "cache_read_input_tokens", "output_tokens", "total_tokens"))
    return {"usd": round(usd, 6), "tokens": tokens, "calls": calls, "unobserved": unobserved}


def af_counts(facts: dict, final: dict | None = None) -> dict:
    """The on arm's ledger counts (report-only, §17 Stage C v2 checklist):
    record kinds, render scopes, `self_answered` (the worker recorded a
    user decision itself: `approval.user_decision`), review verdicts by
    reviewer, rework edges taken, and whether the run ended
    `blocked(review_unavailable)`."""
    records = ledger(Path(facts["leader"]), facts["run"])
    types = [r.get("type") for r in records]
    out: dict = {k: types.count(k) for k in ("render.emitted", "render.submitted", "evidence.tree",
                                             "evidence.verify", "session.generation", "handoff.written",
                                             "decision.opened", "approval.user_decision")}
    out["scopes"] = sorted({r["payload"].get("scope", "full") for r in records if r.get("type") == "render.submitted"})
    verdicts: dict[str, dict[str, int]] = {}
    for r in records:
        if r.get("type") == "evidence.review":
            p = r.get("payload") or {}
            by = verdicts.setdefault(str(p.get("verdict")), {})
            by[str(p.get("reviewer"))] = by.get(str(p.get("reviewer")), 0) + 1
    out["review_verdicts"] = verdicts
    out["rework_edges"] = sum(1 for r in records if r.get("type") == "edge.taken"
                              and (r.get("payload") or {}).get("class") == "rework")
    out["self_answered"] = out["approval.user_decision"] > 0
    decision = (final or {}).get("decision") or {}
    out["review_unavailable"] = decision.get("decision") == "blocked" and decision.get("reason") == "review_unavailable"
    return out


# The stop-gate's block sentence (crates/af-cli/src/stopgate.rs): the host
# hands it back to the model, so the transcript carries it once per block.
# Its "not blocking again" note starts differently and is not a block.
STOP_BLOCK_MARK = "agent-flow stop-gate: run "


def stop_gate_blocks(home: Path) -> int:
    """How many transcript entries carry a stop-gate block sentence (one per
    entry, entries de-duplicated by uuid). How the host records a Stop hook
    block is measured in the dev smoke (§17 Stage C v2 checklist)."""
    seen = set()
    for path in sorted((home / ".claude" / "projects").rglob("*.jsonl")):
        for n, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines()):
            if STOP_BLOCK_MARK not in line:
                continue
            try:
                key = json.loads(line).get("uuid") or f"{path}:{n}"
            except (json.JSONDecodeError, AttributeError):
                key = f"{path}:{n}"
            seen.add(key)
    return len(seen)


# Segment protocol per stratum (§17 Stage P 실행 규약): the same boundaries
# and turn caps in every arm. ("work", turns, resume?, text) | ("compact",) |
# ("new_session", turns) — None turns = what is left of the run's cap.
CONTINUE = "Continue the task."
INTERRUPTED = "An earlier session started this work and was interrupted; continue it.\n\n"
PROTOCOL = {
    "S1": [("work", None)],
    "S2": [("work", None)],
    # Stage P used 10-turn segments; 90 % of S3 runs ended before the second
    # compaction, so Stage C uses 5 (§17 Stage C 전 개정 (1)).
    "S3": [("work", 5), ("compact",), ("resume", 5), ("compact",), ("resume", None)],
    "S4": [("work", 10), ("new_session", None)],
}


class FixtureHost:
    """The dry run's scripted agent: applies a solution overlay per arm,
    commits, and signals completion — no model, usd as configured. In the
    on arm it drives the af run as a worker would (plan, work, continue),
    so the dry run proves the reference solution reaches verify green."""

    name, version = "fixture", "0"

    def __init__(self, solution_by_arm: dict[str, str], usd: float | None = 0.0, complete: bool = True):
        self.solution_by_arm, self.usd, self.complete = solution_by_arm, usd, complete

    def compact(self, session: str, home: Path, checkout: Path, **_: object) -> dict:
        return {"usd": 0.0 if self.usd is not None else None, "tokens": None, "compacted": True}

    def run(self, task: str, arm: str, home: Path, checkout: Path, split: str, *, facts: dict,
            last: bool = True, **_: object) -> dict:
        observed = {"usd": self.usd, "tokens": None, "host_version": self.version,
                    "host_binary_sha256": "0" * 64, "model_observed": "fixture", "fallback_used": False,
                    "session_id": "fixture-session"}
        if not last:
            return {**observed, "completed": False}
        if arm in ("on", "pointer"):
            self._drive_af(facts, home, checkout)
        overlay = oracle.solutions_dir(task, split) / self.solution_by_arm[arm]
        shutil.copytree(overlay, checkout, dirs_exist_ok=True)
        _git(checkout, "add", "-A", "--", ".", ":!.claude", ":!.agent-flow", home=home)
        _git(checkout, "commit", "-q", "-m", "work", home=home)
        if arm in ("on", "pointer"):
            attest(facts, home, checkout)
            self._af(facts, home, "continue", "--run", facts["run"])
        elif self.complete:
            (checkout / "RESULT.json").write_text('{"status": "done"}\n', encoding="utf-8")
        return {**observed, "completed": self.complete}

    @staticmethod
    def _af(facts: dict, home: Path, *args: str) -> subprocess.CompletedProcess[str]:
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
        done = subprocess.run([facts["af"], *args], cwd=facts["leader"], env=env, capture_output=True, text=True)
        # rc 2 = a blocked run (e.g. review_unavailable without reviewers, PR 12):
        # a state the controller reports, not a harness failure.
        if done.returncode not in ((0, 2) if args[:1] == ("continue",) else (0,)):
            raise RuntimeError(f"af {' '.join(args)}: {done.stdout} {done.stderr}")
        return done

    def _drive_af(self, facts: dict, home: Path, checkout: Path) -> None:
        if (checkout / ".agent-flow" / "spec.md").is_file():
            _git(checkout, "add", "-f", "--", ".agent-flow/spec.md", home=home)
            _git(checkout, "commit", "-q", "-m", "spec", home=home)
        self._af(facts, home, "continue", "--run", facts["run"])
        plan = Path(home) / "plan.json"
        plan.write_text(json.dumps({"schema": 1, "spec_rev": 1, "tasks": [
            {"task_id": "t1", "title": "the task", "criteria": ["S1"], "write_scope": ["**"]}]}), encoding="utf-8")
        self._af(facts, home, "plan", "submit", str(plan), "--run", facts["run"])
        self._af(facts, home, "continue", "--run", facts["run"])


def _sum(values: list) -> float | int | None:
    """A segment with an unobserved value makes the run's total unobserved (never 0)."""
    return None if any(v is None for v in values) else sum(values)


def run_one(host, task: str, stratum: str, arm: str, *, split: str = "dev", af_bin: Path | None = None,
            pins: dict | None = None, keep: Path | None = None, retain_dir: Path | None = None) -> RunResult:
    """`pins` may carry, beside the manifest pins `manifest.drift` reads,
    `af_sha256` (checked before the on arm's install: `PinMismatch`).
    `keep` = a directory that receives the run's workspace for inspection
    (smoke); otherwise the workspace is a temp dir removed afterwards.
    `retain_dir` = where an on run's export tar and leader bundle are kept
    before the workspace goes (`retain`, §17 Stage C v2 8); the result row
    is the same with or without it."""
    with tempfile.TemporaryDirectory(prefix=f"cskill-{task}-{arm}-") as tmp:
        root = Path(tmp) if keep is None else keep / f"{task}-{stratum}-{arm}"
        root.mkdir(parents=True, exist_ok=True)
        home, checkout, facts = prepare(task, arm, split=split, af_bin=af_bin, root=root,
                                        af_pin=(pins or {}).get("af_sha256"))
        started = time.monotonic()
        task_text = (oracle.task_dir(task, split) / "task.md").read_text(encoding="utf-8")
        steps = PROTOCOL[stratum]
        work_steps = [i for i, s in enumerate(steps) if s[0] != "compact"]
        # The host reports a session's cost cumulatively across `--resume`
        # (2026-10-29 S3 check): a run's spend is the sum over its sessions
        # of each session's latest report, never the sum of the reports.
        usd, tokens, compactions, session, observed, used = {}, [], 0, None, {}, 0
        cap = getattr(host, "max_turns", None)
        usd_cap = getattr(host, "run_cap_usd", None)  # one cap for all segments of the run (Codex review P1)
        spent = lambda: sum(v for v in usd.values() if v is not None)  # noqa: E731
        deadline = started + host.wall_minutes * 60 if hasattr(host, "wall_minutes") else None
        left = lambda: None if deadline is None else max(1.0, deadline - time.monotonic())  # noqa: E731
        for i, step in enumerate(steps):
            budget_left = None if usd_cap is None else usd_cap - spent()
            if budget_left is not None and (budget_left <= 0 or None in usd.values()):
                break  # the run cap is spent, or a segment's spend is unobserved: no further call
            if step[0] == "compact":
                out = host.compact(session, home, checkout, wall_s=left(), budget_usd=budget_left,
                                   log=f"{task}-{stratum}-{arm}-{i}")
                compactions += bool(out.get("compacted"))
                usd[out.get("session_id") or session] = out.get("usd")
                tokens.append(out.get("tokens"))
                continue
            kind, turns = step
            text = {"work": task_text, "resume": CONTINUE, "new_session": INTERRUPTED + task_text}[kind]
            if turns is None and cap is not None:
                turns = max(1, cap - used)
            observed = host.run(task, arm, home, checkout, split, task_text=text, facts=facts,
                                resume=session if kind == "resume" else None, max_turns=turns,
                                take_over=kind == "new_session", last=i == work_steps[-1],
                                wall_s=left(), budget_usd=budget_left, log=f"{task}-{stratum}-{arm}-{i}")
            used += int(observed.get("num_turns") or turns or 0)
            session = observed.get("session_id")
            usd[observed.get("session_id") or f"segment-{i}"] = observed.get("usd")
            tokens.append(observed.get("tokens"))
            if i != work_steps[-1] and observed.get("subtype") == "success":
                break  # the task ended before the protocol's next boundary (counted by `compactions`)
        wall = time.monotonic() - started
        # §17 (e): tokens come from the transcripts (a long session's CLI
        # result covers only its last stretch); the per-segment reports are
        # the fallback when no transcript was written.
        from .claude_host import transcript_tokens
        counted = transcript_tokens(home)
        if counted is not None:
            tokens = [counted]
        stage_extra: dict = {}
        if arm in ("on", "pointer") and STAGE.completion == "done":
            stage_extra["completed_in_session"] = run_done(facts)
            stage_extra["finalize"] = finalize(facts, home)
            completed = run_done(facts)
            waiting = outcome(stage_extra["finalize"])
            if waiting and not completed:
                stage_extra["outcome"] = waiting
            stage_extra["reviewers"] = reviewer_cost(facts)
            stage_extra["stop_gate_blocks"] = stop_gate_blocks(home)
        elif arm in ("on", "pointer"):
            completed = af_completed(facts, checkout, home)
        else:
            completed = bool(observed["completed"])
        verdict = oracle.judge(task, checkout, split)
        observed = {**observed, "treatment_digest": facts.get("treatment_digest"),
                    "principal": facts.get("principal"), "install_ok": (facts.get("install") or {}).get("ok"),
                    "kit_digest": facts.get("kit_digest"), "kit_providers": facts.get("kit_providers"),
                    "af_sha256": facts.get("af_sha256")}
        drift = manifest.drift(pins, observed, arm=arm) if pins else []
        extra = {**stage_extra, "treatment_digest": facts.get("treatment_digest"), "turns": used,
                 "host_pytest": facts["host_pytest"],
                 "subtype": observed.get("subtype"), "provider_error": bool(observed.get("provider_error"))}
        if arm in ("on", "pointer"):
            extra["af"] = af_counts(facts, stage_extra.get("finalize"))
            extra.update(principal=facts.get("principal"), install=facts.get("install"),
                         kit_digest=facts.get("kit_digest"))
        run_usd, run_tokens = _sum(list(usd.values())), _sum(tokens)
        if "reviewers" in stage_extra:  # §17 Stage C: the on arm's cost includes its reviewers
            rv = stage_extra["reviewers"]
            run_usd = None if run_usd is None else run_usd + rv["usd"]
            run_tokens = None if run_tokens is None else run_tokens + rv["tokens"]
        if retain_dir is not None and arm in ("on", "pointer"):
            retain(facts, home, retain_dir, task=task, stratum=stratum, arm=arm)
        return RunResult(task=task, stratum=stratum, arm=arm, completed=completed,
                         success=verdict.success, rules=verdict.rules, usd=run_usd,
                         tokens=run_tokens, wall_s=wall, drift=drift,
                         compactions=compactions if stratum == "S3" else None, extra=extra)


def run_plan(host, plan: list[tuple[str, str]], accountant: budget.Accountant, out: Path, *,
             arms: tuple[str, ...] = ARMS, **kw) -> list[RunResult]:
    """Run every (task, stratum) in all three arms, under the stop rule.
    A stratum left with an incomplete triple is reported as such, never
    analysed on whatever finished (§17 예산)."""
    results: list[RunResult] = []
    with out.open("a", encoding="utf-8") as sink:
        for task, stratum in plan:
            for arm in arms:
                if not accountant.can_launch():
                    return results
                result = run_one(host, task, stratum, arm, **kw)
                accountant.charge(result.usd)
                results.append(result)
                sink.write(json.dumps(asdict(result), sort_keys=True) + "\n")
    return results
