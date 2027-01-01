"""Helpers for the graph interpreter guards (design §6 `continue`, §10 composition graph, §20.2 PR 11).

A fixture run is a ledger written with ``ledger_fixture`` (no implementation
involved) under an installed repository. The guards add the facts a real run
would observe (trees, verify and review receipts, spec evidence) as records
and let ``af continue --run <id>`` carry out what ``next()`` decides: it
appends ``edge.taken`` (and ``spec.checked``·``node.adopted``·``run.done``)
records itself. ``af replay --run <id>`` then checks the recorded
``edge.taken`` and ``run.blocked`` columns against the interpreter.

Output contract read here: the first stdout line of ``continue`` is its JSON
report ``{run, decision, appended, observed, render?}``; ``replay`` prints one
JSON object ``{rows, checked, edges[{seq, recorded, recomputed, decision,
match}], final, verdict, …}``.
"""

from __future__ import annotations

import hashlib
import hmac
import json
import subprocess
from pathlib import Path

import install_helpers as ih
import ledger_fixture as lf

REPO = Path(__file__).resolve().parent.parent
WORK_PROMPT = REPO / "assets" / "compositions" / "core-stage1" / "prompts" / "work.md"
SECRET = b"fixture-run-secret"


def env(home: Path, extra: dict | None = None) -> dict:
    out = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    out.update(extra or {})
    return out


def af(af_bin: Path, repo: Path, *args: str, extra: dict | None = None,
       stdin: str | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run([str(af_bin), *args], cwd=repo, env=env(repo, extra), input=stdin,
                          capture_output=True, text=True, timeout=120, check=False)


def strip(records: list[dict]) -> list[dict]:
    """Sealed records back to the unsealed form ``ledger_fixture.seal`` takes."""
    return [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")} for r in records]


class Run:
    """One fixture run in an installed repository."""

    def __init__(self, af_bin: Path, repo: Path, n: int, records: list[dict]):
        self.af_bin, self.repo, self.run = af_bin, repo, lf.run_id(n)
        self.common = repo / ".git"
        self.ledger = lf.write_run(self.common, self.run, records)
        directory = lf.run_dir(self.common, self.run)
        (directory / "secret").write_bytes(SECRET)
        prompts = directory / "bundle" / "prompts"
        prompts.mkdir(parents=True, exist_ok=True)
        (prompts / "work.md").write_bytes(WORK_PROMPT.read_bytes())

    def records(self) -> list[dict]:
        return lf.read_records(self.ledger)

    def types(self) -> list[str]:
        return [r["type"] for r in self.records()]

    def add(self, *records: dict) -> None:
        """Append fixture facts (re-sealed after what ``af`` appended)."""
        sealed = lf.seal(self.run, strip(self.records()) + list(records))
        self.ledger.write_bytes(lf.ledger_bytes(sealed))

    def cont(self, extra: dict | None = None) -> subprocess.CompletedProcess[str]:
        return af(self.af_bin, self.repo, "continue", "--run", self.run, extra=extra)

    def decision(self, extra: dict | None = None) -> dict:
        result = self.cont(extra)
        assert result.stdout, result.stderr
        return json.loads(result.stdout.splitlines()[0])["decision"]

    def replay(self) -> tuple[int, dict]:
        result = af(self.af_bin, self.repo, "replay", "--run", self.run)
        return result.returncode, json.loads(result.stdout)

    def active(self) -> str:
        """The active invocation id (the last entered one)."""
        out = ""
        for r in self.records():
            if r["type"] == "node.entered":
                out = r["payload"]["invocation"]
            elif r["type"] == "edge.taken":
                out = r["payload"]["to_invocation"]
        return out

    def next_invocation(self) -> str:
        """The id the next entered invocation gets (`i<n>`: the n-th entry)."""
        n = sum(1 for r in self.records() if r["type"] in ("node.entered", "edge.taken"))
        return f"i{n + 1}"

    def edges(self) -> list[dict]:
        return [r["payload"] for r in self.records() if r["type"] == "edge.taken"]

    def token(self, task: str = "t1") -> str:
        """The attempt token of the task's latest attempt (design §4.2: HMAC over canonical [task, attempt, nonce])."""
        reserved = [r["payload"] for r in self.records()
                    if r["type"] == "attempt.reserved" and r["payload"]["task"] == task][-1]
        message = lf.canonical([task, reserved["attempt"], reserved["nonce"]])
        return hmac.new(SECRET, message, hashlib.sha256).hexdigest()

    def render(self, token: str | None = None, task: str = "t1") -> subprocess.CompletedProcess[str]:
        extra = {} if token is None else {"AF_ATTEMPT_TOKEN": token}
        return af(self.af_bin, self.repo, "render", "--task", task, "--run", self.run, extra=extra)


# What `continue` answers at a review node of a fixture run (design §9, PR 12):
# the controller runs the reviewers itself, and the fixture repository pins
# no reviewer provider — the pool is empty, so the review job records the
# missing slots as `unavailable` and the run is `blocked(review_unavailable)`
# until review receipts arrive (the fixture adds them as records).
AT_REVIEW = {"decision": "blocked", "reason": "review_unavailable"}


def repo(af_bin: Path, tmp_path: Path) -> Path:
    return ih.install_repo(af_bin, tmp_path / "repo")


# --- receipts a real run would observe ----------------------------------------------

def tree(sha: str, changed: list[str] | None = None) -> dict:
    return lf.evidence_tree(sha, changed or ["src/a.py"])


def verify(sha: str, result: str = "green") -> dict:
    return lf.evidence_verify(sha, result)


def review(sha: str, verdict: str = "approve", reviewer: str = "fixture-a") -> dict:
    return lf.rec("evidence.review", {
        "sha": sha, "tree_hash": sha, "verdict": verdict, "reviewer": reviewer, "angle": None,
        "provenance": {"provider_path": "/usr/bin/fixture-reviewer", "provider_version": "1",
                       "provider_digest": lf.DIGEST, "template_digest": lf.DIGEST,
                       "render_format": "two-layer/4", "managed_hooks_present": None},
    })


def spec_met(sha: str, spec_id: str = "S1", met: bool = True, rev: int = 1, kind: str = "test",
             target: str | None = "test_flag") -> dict:
    return lf.rec("evidence.spec", {"spec_id": spec_id, "spec_rev": rev, "sha": sha,
                                    "verifier": {"kind": kind, "target": target}, "met": met})


def integrity(sha: str, ok: bool = True, flags: dict | None = None, tree_hash: str | None = None) -> dict:
    """The controller's integrity receipt for a target (design §9, v2.10.14: a required done premise)."""
    payload = {"sha": sha, "ok": ok, "flags": flags or {}}
    if tree_hash is not None:
        payload["tree_hash"] = tree_hash
    return lf.rec("evidence.integrity", payload)


def item_digest(item: dict) -> str:
    """`approval.spec_item.item_digest` = sha256(canonical{spec_id, requirement, verifier}) (v2.10.14)."""
    verifier = {"kind": item["verifier"]["kind"], "target": item["verifier"].get("target")}
    return hashlib.sha256(lf.canonical({"spec_id": item["spec_id"], "requirement": item["requirement"],
                                        "verifier": verifier})).hexdigest()


def approve(item: dict, rev: int = 1, digest: str | None = None) -> dict:
    return lf.rec("approval.spec_item", {"spec_id": item["spec_id"], "item_digest": digest or item_digest(item),
                                         "spec_rev": rev, "authorized_by": lf.AUTHORIZED,
                                         "recorded_by": lf.RECORDED})


def at_work() -> list[dict]:
    """A fixture run at its work node with attempt 1 of t1 (``ledger_fixture.base_run``)."""
    return lf.base_run()
