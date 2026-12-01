"""The L-D host conformance runner (design §32.x `feat/1b-host-conformance`,
§19 host conformance row, multi r1 §4.1).

Two parts, both black-box (they drive the installed ``af`` and read what it
leaves on disk; nothing imports the implementation):

* the **hook layer**: host payload fixtures under
  ``tests/fixtures/host/conformance/<host>/`` are filled from a scenario of
  ``scenarios.json`` and fed to ``af hook <name> [--host h]``; exit code,
  stdout, stderr fragments, the ws spool and the binding log are compared
  with per-host expectations;
* the **host-invariant projection** (schema 1): a run's ledger reduced to a
  Decision column and a fact column with the host columns masked, run-scoped
  values renamed and references renumbered — the oracle the C18/C08 rows and
  the negative controls compare.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf

HERE = Path(__file__).resolve().parent
CONFORMANCE = HERE / "fixtures" / "host" / "conformance"
REPO = HERE.parent
ASSET = REPO / "assets" / "conformance.json"
HOSTS = ("claude", "codex", "omp", "pi", "agy", "generic")
ROLES = ("session", "worker", "reviewer")
SESSION = "sess-conf"
PROJECTION_SCHEMA = 1


def load(name: str) -> dict:
    return json.loads((CONFORMANCE / name).read_text(encoding="utf-8"))


def catalog() -> dict:
    return load("catalog.json")


def scenarios() -> dict:
    return load("scenarios.json")["scenarios"]


def asset() -> dict:
    return json.loads(ASSET.read_text(encoding="utf-8"))


def canonical(value) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def fixtures_digest(host: str) -> str | None:
    """sha256 of the canonical `{relative path: sha256}` map of a host's fixtures."""
    root = CONFORMANCE / host
    files = sorted(p for p in root.rglob("*") if p.is_file()) if root.is_dir() else []
    if not files:
        return None
    return sha256(canonical({p.relative_to(root).as_posix(): sha256(p.read_bytes()) for p in files}))


def capabilities(af_bin: Path, cwd: Path, host: str) -> dict | None:
    result = subprocess.run([str(af_bin), "host", "capabilities", "--host", host], cwd=cwd,
                            env={"PATH": "/usr/bin:/bin", "HOME": str(cwd), "LC_ALL": "C"},
                            capture_output=True, timeout=60, check=False)
    if result.returncode != 0:
        return None
    return json.loads(result.stdout)


def adapter_digest(af_bin: Path, cwd: Path, host: str) -> str | None:
    caps = capabilities(af_bin, cwd, host)
    return None if caps is None else sha256(canonical(caps))


# --- grade derivation (design §32.x; the guard's own copy of the rule) -------------

GRADE_ORDER = {"unsupported": 0, "degraded": 1, "full": 2}


def derive(row: dict, caps: dict | None) -> dict:
    checks = row["checks"].values()
    ld_ok = all(c["ld"] != "no_adapter" for c in checks)
    lh = [c["lh"] for c in checks if c["lh"] != "not_applicable"]
    measured = bool(lh) and all(v == "pass" for v in lh)
    complete = all(c["ld"] != "deferred" for c in checks)
    delta = [] if caps is None else caps["degraded_delta"]
    grades = {}
    for role in ROLES:
        if caps is None or not caps["roles"][role]["available"] or not ld_ok:
            grades[role] = "unsupported"
        elif delta or not measured or not complete:
            grades[role] = "degraded"
        else:
            grades[role] = "full"
    dated = sorted((m for m in row["measurements"] if m["check"] != "probe"), key=lambda m: m["date"])
    last = dated[-1]["host_version"] if dated else None
    return {"grades": grades, "measured": measured, "last_verified_version": last, "delta": delta}


# --- hook-layer runner --------------------------------------------------------------

def fill(node, values: dict[str, str]):
    if isinstance(node, dict):
        return {k: fill(v, values) for k, v in node.items()}
    if isinstance(node, list):
        return [fill(v, values) for v in node]
    if isinstance(node, str):
        for name, value in values.items():
            node = node.replace("${" + name + "}", value)
    return node


INSTALL_ARGS = {"claude": (), "generic": ("--hosts", "none"), "codex": ("--hosts", "codex"),
                "omp": ("--hosts", "omp"), "pi": ("--hosts", "pi"), "agy": ("--hosts", "agy")}
# The post-tool fixture a host binds from (`bound` rows).
BIND_FIXTURE = {"claude": "claude/post_tool_use.json", "codex": "codex/post_tool_use.json",
                "omp": "omp/tool_result.json", "pi": "pi/tool_result.json"}


def setup(af_bin: Path, tmp: Path, host: str, pending: str | None = None) -> tuple[bh.Repo, bh.Run]:
    """A leader with one active fixture run; that host's hooks registered (generic: none).

    ``pending="verify"`` adds the work → verify edge: a controller step is due (C11)."""
    home = tmp / "home"
    home.mkdir(parents=True)
    leader = lf.make_repo(tmp / "leader")
    repo = bh.Repo(tmp=tmp, home=home, leader=leader, af_bin=af_bin)
    repo.commit(leader, "README.md", "base\n", "readme")
    ih.ok_install(af_bin, leader, home, *INSTALL_ARGS[host])
    extra = lf.to_verify(lf.SHA_B, ["a.txt"]) if pending == "verify" else None
    return repo, bh.make_run(repo, 1, extra=extra)


def receipt(verb: str, run: str) -> str:
    """The `continue_receipt:` line an rc-0 lifecycle call ends with (#327)."""
    body = {"schema": 1, "verb": verb, "run": run, "exit": 0}
    return f"continue_receipt: {json.dumps(body, separators=(',', ':'))}\n"


def context(repo: bh.Repo, run: bh.Run) -> dict[str, str]:
    return {"WS": run.ws, "WS_PATH": str(run.path), "LEADER": str(repo.leader), "HOME": str(repo.home),
            "LIFECYCLE": bh.lifecycle_stdout(run), "SESSION": SESSION,
            "RECEIPT_STATUS": receipt("status", run.run), "RECEIPT_CONTINUE": receipt("continue", run.run)}


def bind_as(repo: bh.Repo, run: bh.Run, host: str) -> None:
    """Bind session sess-conf of `host` from that host's own post-tool payload."""
    ctx = context(repo, run)
    data = payload(BIND_FIXTURE[host], {**ctx, "COMMAND": f"af continue --worktree {run.ws}", "CWD": str(run.path),
                                        "STDOUT": ctx["LIFECYCLE"] + ctx["RECEIPT_CONTINUE"]})
    result = run_hook(repo, "bind-host-worktree", host, data, run.path)
    assert result.returncode == 0, result.stderr
    assert live_count(repo, run) == 1, (host, result.stdout, result.stderr)


def payload(fixture: str, values: dict[str, str]) -> dict:
    record = load(fixture)
    return fill(record["payload"], values)


def step_values(step: dict, ctx: dict[str, str]) -> dict[str, str]:
    values = dict(ctx)
    for key, value in step.get("fill", {}).items():
        values[key] = fill(value, ctx)
    return values


def run_hook(repo: bh.Repo, name: str, host_flag: str | None, data: dict, cwd: Path) -> subprocess.CompletedProcess[str]:
    args = [str(repo.binary), "hook", name]
    if host_flag is not None:
        args += ["--host", host_flag]
    result = subprocess.run(args, cwd=cwd, env=ih.env(repo.home), input=json.dumps(data).encode("utf-8"),
                            capture_output=True, timeout=60, check=False)
    return subprocess.CompletedProcess(result.args, result.returncode, result.stdout.decode("utf-8", "replace"),
                                       result.stderr.decode("utf-8", "replace"))


def live_count(repo: bh.Repo, run: bh.Run) -> int:
    return live_count_run(repo, run.run)


def live_count_run(repo: bh.Repo, run: str) -> int:
    return sum(1 for b in bh.live_bindings(repo) if b["run"] == run)


def subset(expected, actual) -> bool:
    if isinstance(expected, dict):
        return isinstance(actual, dict) and all(k in actual and subset(v, actual[k]) for k, v in expected.items())
    return expected == actual


def check_step(repo: bh.Repo, run: bh.Run, step: dict, result: subprocess.CompletedProcess[str],
               ctx: dict[str, str]) -> list[str]:
    """Every mismatch between a hook result and the step's expectations."""
    expect = fill(step["expect"], ctx)
    problems = []
    if result.returncode != expect["exit"]:
        problems.append(f"exit {result.returncode} != {expect['exit']} (stderr: {result.stderr.strip()[:300]})")
    stdout = expect.get("stdout", None if "stdout_has" in expect else "")
    if stdout is None:
        pass
    elif stdout == "":
        if result.stdout != "":
            problems.append(f"stdout not empty: {result.stdout[:200]!r}")
    elif not subset(stdout["json"], json.loads(result.stdout or "null")):
        problems.append(f"stdout {result.stdout[:300]!r} lacks {stdout['json']}")
    for fragment in expect.get("stdout_has", []):
        if fragment not in result.stdout:
            problems.append(f"stdout lacks {fragment!r}: {result.stdout.strip()[:300]}")
    for fragment in expect.get("stderr_has", []):
        if fragment not in result.stderr:
            problems.append(f"stderr lacks {fragment!r}: {result.stderr.strip()[:300]}")
    if "spool" in expect:
        records = bh.spool_records(run.path)
        if len(records) != expect["spool"]["count"]:
            problems.append(f"spool count {len(records)} != {expect['spool']['count']}")
        elif "last" in expect["spool"] and not subset(expect["spool"]["last"], records[-1]):
            problems.append(f"spool record {records[-1]} lacks {expect['spool']['last']}")
    if "bindings" in expect and live_count(repo, run) != expect["bindings"]:
        problems.append(f"live bindings {live_count(repo, run)} != {expect['bindings']}")
    return problems


def run_scenario(af_bin: Path, tmp: Path, scenario: dict, host: str) -> list[str]:
    row = scenario["hosts"][host]
    repo, run = setup(af_bin, tmp, host, row.get("pending"))
    ctx = context(repo, run)
    if row.get("bound"):
        bind_as(repo, run, host)
    problems = []
    for i, step in enumerate(row["steps"]):
        values = step_values(step, ctx)
        data = {**payload(step["fixture"], values), **step.get("set", {})}
        cwd = Path(fill(step.get("cwd", "${WS_PATH}"), ctx))
        result = run_hook(repo, step["hook"], step.get("host_flag"), data, cwd)
        problems += [f"step {i} ({step['hook']}): {p}" for p in check_step(repo, run, step, result, ctx)]
    return problems


# --- projection schema 1 -------------------------------------------------------------

# multi r1 §4.1 (ii) plus the hook-channel observations of §33.1/§33.10/§33.11
# (`render.submitted`, `session.generation`, `session.compacting`: recorded from a
# hook's own output or event, never a `next()` input).
MASKED_TYPES = {"worker.turn_started", "worker.turn_ended", "cost.call", "toolchain.observed", "leader.observed",
                "render.submitted", "session.generation", "session.compacting"}
WORKER_HOST_FIELDS = ("host", "host_version", "session_id", "pid", "start_time", "pgid", "launch")
RUN_SCOPED = {
    "attempt.reserved": ("nonce",),
    "run.created": ("repo_id",),
    "ws.allocated": ("identity",),
    "render.emitted": ("render_digest", "suffix_digest"),
}
OID = re.compile(r"^[0-9a-f]{40}$")
SEQ_REFS = {"edge.taken": ("facts", "inputs"), "node.entered": ("inputs",)}


def masked(record: dict) -> bool:
    if record["type"] in MASKED_TYPES:
        return True
    return record["type"] == "evidence.command" and record["payload"].get("source") == "hook"


class Renamer:
    """First-appearance renaming of run-scoped values (equality structure kept)."""

    def __init__(self, root: str, run: str, repo_id: str | None = None):
        self.root, self.run, self.repo_id = root.rstrip("/"), run, repo_id
        self.oids: dict[str, str] = {}
        self.observations: dict[int, int] = {}

    def text(self, value: str) -> str:
        if OID.match(value):
            return self.oids.setdefault(value, f"oid:{len(self.oids)}")
        value = value.replace(self.root, "<root>").replace(self.run, "<run>")
        return value.replace(self.repo_id, "<repo>") if self.repo_id else value

    def content(self, data: bytes) -> str:
        """A run file's digest after the same renaming (its run-scoped values only)."""
        text = data.decode("utf-8", "replace")
        text = re.sub(r"(?<![0-9a-f])[0-9a-f]{40}(?![0-9a-f])", lambda m: self.text(m.group()), text)
        text = text.replace(self.root, "<root>").replace(self.run, "<run>")
        if self.repo_id:
            text = text.replace(self.repo_id, "<repo>")
        return "renamed:" + sha256(text.encode("utf-8"))

    def walk(self, node, key: str | None = None):
        if isinstance(node, dict):
            out = {}
            for k, v in node.items():
                if k in ("actor", "recorded_by"):
                    continue
                if k == "observation_seq" and isinstance(v, int):
                    out[k] = self.observations.setdefault(v, len(self.observations))
                    continue
                out[k] = self.walk(v, k)
            if "source" in out and key == "authorized_by":
                del out["source"]
            return out
        if isinstance(node, list):
            return [self.walk(v) for v in node]
        if isinstance(node, str):
            return self.text(node)
        return node


def _run_file_digest(renamer: Renamer, record: dict, run_dir: Path | None, ws: Path | None) -> None:
    """Rule 4 for digests of controller-read run files whose bytes embed run-scoped
    values (the handoff names the attested sha, the verify receipt the verified sha):
    the recorded digest becomes the digest of the file after the same renaming, so
    any other content difference still shows. Without the file the digest stays."""
    payload = record["payload"]
    if record["type"] == "handoff.written" and ws is not None and isinstance(payload.get("path"), str):
        path, holder = ws / payload["path"], payload
    elif record["type"] == "evidence.verify" and run_dir is not None and isinstance(payload.get("receipt"), dict):
        path, holder = run_dir / "verify" / f"{record['seq']}.json", payload["receipt"]
    else:
        return
    if path.is_file() and sha256(path.read_bytes()) == holder.get("sha256"):
        holder["sha256"] = renamer.content(path.read_bytes())


def projection(records: list[dict], rows: list[dict], *, root: Path, run: str,
               run_dir: Path | None = None, ws: Path | None = None) -> dict:
    """Schema 1: `{schema, decisions[], facts[]}` (design §32.x)."""
    repo_id = next((r["payload"].get("repo_id") for r in records if r["type"] == "run.created"), None)
    renamer = Renamer(str(root), run, repo_id)
    kept = [r for r in records if not masked(r)]
    new_seq = {r["seq"]: i for i, r in enumerate(kept)}

    def ref(seq):
        return new_seq.get(seq, "masked") if isinstance(seq, int) else seq

    facts = []
    for r in kept:
        r = json.loads(json.dumps(r))
        _run_file_digest(renamer, r, run_dir, ws)
        payload = r["payload"]
        kind = r["type"]
        if kind == "run.created":
            payload.pop("host_compat", None)
        if kind == "ws.allocated":
            # §32.x feat/1b-multi 2: the registered hosts' files (a host column).
            payload.pop("host_registrations", None)
            payload.pop("skill_exports", None)
        if kind == "worker.started":
            for k in WORKER_HOST_FIELDS:
                payload.pop(k, None)
        for k in RUN_SCOPED.get(kind, ()):
            if k in payload:
                payload[k] = "<run-scoped>"
        if kind == "render.emitted" and "render_ref" in payload:
            payload["render_ref"] = "<run-scoped>"  # a run-dir file named by run id and seq, and its digest
        receipt = payload.get("receipt_ref") if kind == "node.adopted" else None
        if isinstance(receipt, str) and re.fullmatch(r"seq:\d+", receipt):
            payload["receipt_ref"] = f"seq:{ref(int(receipt[4:]))}"
        for k in SEQ_REFS.get(kind, ()):
            value = payload.get(k)
            if isinstance(value, list):
                payload[k] = [ref(s) for s in value]
            elif isinstance(value, dict):
                payload[k] = {name: ref(s) for name, s in value.items()}
        fact = {"type": kind, "payload": renamer.walk(payload)}
        for k in ("task", "attempt"):
            if k in r:
                fact[k] = r[k]
        facts.append(fact)
    decisions = []
    for row in rows:
        decision = renamer.walk(row["decision"])
        if not decisions or decisions[-1] != decision:
            decisions.append(decision)
    return {"schema": PROJECTION_SCHEMA, "decisions": decisions, "facts": facts}


def replay_rows(binary: Path, cwd: Path, home: Path, run: str, *, diverged_ok: bool = False) -> list[dict]:
    """`af replay` rows; a tampered ledger may replay as `diverged` (rc 1) — its rows still count."""
    result = ih.run(binary, "replay", "--run", run, cwd=cwd, home=home)
    assert result.returncode == 0 or (diverged_ok and result.returncode == 1), result.stdout + result.stderr
    return json.loads(result.stdout)["rows"]


def reseal(common: Path, run: str, records: list[dict]) -> None:
    """Rewrite a run's ledger with `records` (resealed: seq, prev_hash, hash)."""
    bare = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")} for r in records]
    lf.write_run(common, run, bare)
