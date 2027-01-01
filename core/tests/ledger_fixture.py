"""Ledger fixtures for the black-box guards (design §5, independent of the Rust code).

The ledger of run ``<id>`` lives at
``<git common dir>/agent-flow/runs/<id>/ledger.jsonl``; the run's lock file
is ``ledger.lock`` next to it. Each line is the canonical JSON of one record
(sorted keys, no insignificant whitespace, UTF-8, LF):

    {"seq", "ts", "type", "run", "task"?, "attempt"?, "actor", "payload",
     "schema", "prev_hash", "hash"}

``seq`` starts at 1 and is contiguous; ``prev_hash`` of the first record is
64 zeros; ``hash`` is the lowercase hex sha256 of the canonical JSON of the
record without its ``hash`` key. The first record is ``run.created``.

The builders below write payloads with every field schema 1 requires. They
never call ``af``; the guards compare what ``af`` reports against them.
"""

from __future__ import annotations

import copy
import hashlib
import json
import os
import subprocess
import tomllib
from pathlib import Path

GENESIS = "0" * 64
SCHEMA = 1
KIT_VERSION = tomllib.loads((Path(__file__).resolve().parent.parent / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
SHA_A = "a" * 40
SHA_B = "b" * 40
SHA_C = "c" * 40
DIGEST = "d" * 64
# The bundle copy of a fixture run (`runs/<id>/bundle/composition.yaml`, design §5 v2.10.10).
FIXTURE_COMPOSITION = b"id: fixture\nversion: 1\n"
FIXTURE_COMPOSITION_DIGEST = hashlib.sha256(FIXTURE_COMPOSITION).hexdigest()
# The kit's work prompt: a pinned bundle member like the composition copy
# (design §33.3, 2026-10-28 — `bundle/<prompt_ref>` against `graph.prompts`).
WORK_PROMPT = (Path(__file__).resolve().parent.parent / "assets" / "compositions"
               / "core-stage1" / "prompts" / "work.md").read_bytes()
WORK_PROMPT_DIGEST = hashlib.sha256(WORK_PROMPT).hexdigest()
JUDGE_RULES_JSON = b'{"digest":"789eb4b2fbbf4f2e66cca21e4ccd257034863659c260f69a08ee72f7c8ca1057","version":1}'
JUDGE_RULES_DIGEST = hashlib.sha256(JUDGE_RULES_JSON).hexdigest()
# The golden `digest_expanded` of the built-in core-stage1@1 (design §10.3·§10.4:
# `next()` interprets only a pinned expansion the kit reproduces, #224). A kit
# whose expansion differs reads every fixture as `blocked(bundle_invalid)`;
# `test_composition.py` holds `af start` and `af decl check composition` to it.
CORE_STAGE1_EXPANDED = "f4227b36f42f26f8dba6a687bfb2944d1ceefc7e5ee91a810a344104ff300642"


def canonical(obj) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def run_id(n: int) -> str:
    """A deterministic, well-formed UUIDv7 (lowercase, version 7, variant 10)."""
    h = f"{n:032x}"
    return f"0192f3a4-5b6c-7{h[-3:]}-8{h[-7:-4]}-{h[-12:]}"


def actor(kind: str = "controller", **extra) -> dict:
    out = {"kind": kind}
    out.update(extra)
    return out


def rec(kind: str, payload: dict, *, task: str | None = None, attempt: int | None = None,
        who: dict | None = None, ts: str = "2026-10-27T00:00:00Z") -> dict:
    record = {"ts": ts, "type": kind, "actor": who or actor(), "payload": payload, "schema": SCHEMA}
    if task is not None:
        record["task"] = task
    if attempt is not None:
        record["attempt"] = attempt
    return record


def seal(run: str, records: list[dict]) -> list[dict]:
    """Assign run, seq, prev_hash and hash; returns new dicts."""
    out = []
    prev = GENESIS
    for seq, record in enumerate(records, start=1):
        item = copy.deepcopy(record)
        item.pop("hash", None)
        item["run"] = run
        item["seq"] = seq
        item["prev_hash"] = prev
        item["hash"] = hashlib.sha256(canonical(item)).hexdigest()
        prev = item["hash"]
        out.append(item)
    return out


def ledger_bytes(sealed: list[dict]) -> bytes:
    return b"".join(canonical(item) + b"\n" for item in sealed)


def git(cwd: Path, *args: str) -> str:
    # Fixture git never starts detached auto-maintenance (git >= 2.4x commit runs
    # `maintenance run --auto --detach`): its transient `objects/maintenance.lock`
    # would race the tree snapshots the guards compare.
    env = {"PATH": "/usr/bin:/bin", "HOME": str(cwd), "LC_ALL": "C",
           "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
           "GIT_CONFIG_COUNT": "2",
           "GIT_CONFIG_KEY_0": "maintenance.auto", "GIT_CONFIG_VALUE_0": "false",
           "GIT_CONFIG_KEY_1": "gc.auto", "GIT_CONFIG_VALUE_1": "0"}
    result = subprocess.run(["git", *args], cwd=cwd, env=env, capture_output=True, text=True, check=True)
    return result.stdout.strip()


def make_repo(path: Path) -> Path:
    path.mkdir(parents=True, exist_ok=True)
    git(path, "init", "-q", "-b", "main")
    git(path, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "--allow-empty", "-m", "init")
    return path


def run_dir(common: Path, run: str) -> Path:
    return common / "agent-flow" / "runs" / run


def write_run(common: Path, run: str, records: list[dict]) -> Path:
    """Seal ``records`` and write them as the ledger of ``run``; returns the ledger path."""
    directory = run_dir(common, run)
    directory.mkdir(parents=True, exist_ok=True, mode=0o700)
    for part in (common / "agent-flow", common / "agent-flow" / "runs", directory):
        os.chmod(part, 0o700)
    ledger = directory / "ledger.jsonl"
    ledger.write_bytes(ledger_bytes(seal(run, records)))
    os.chmod(ledger, 0o600)
    # A run that pinned a bundle has its copy (`start` writes it; design §5
    # v2.10.10: an absent copy is `bundle.observed{missing}`, not "none").
    bundle = directory / "bundle"
    if any(r.get("type") == "bundle.pinned" for r in records) and not bundle.exists():
        bundle.mkdir(mode=0o700)
        (bundle / "composition.yaml").write_bytes(FIXTURE_COMPOSITION)
        (bundle / "prompts").mkdir(mode=0o700)
        (bundle / "prompts" / "work.md").write_bytes(WORK_PROMPT)
        (bundle / "af-judge-rules.json").write_bytes(JUDGE_RULES_JSON)
    return ledger


def make_lock(directory: Path) -> Path:
    """Create the run lock as `af` does: `ledger.lock` and its hard-link anchor `ledger.lock.anchor`."""
    lock = directory / "ledger.lock"
    fd = os.open(lock, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
    os.close(fd)
    os.link(lock, directory / "ledger.lock.anchor")
    return lock


def read_records(ledger: Path) -> list[dict]:
    return [json.loads(line) for line in ledger.read_bytes().splitlines()]


# --- payload builders (schema 1) -------------------------------------------------

def run_created(**over) -> dict:
    payload = {
        "kit_version": KIT_VERSION,
        "render_format": "two-layer/4",
        "pricing_digest": DIGEST,
        "prompt_protocol_digest": DIGEST,
        "providers": [{"role": "reviewer", "model": "claude-opus-5-5"}],
        "host_compat": {
            "host": "claude",
            "registered": True,
            "observed": "claude",
            "roles": ["worker"],
            "grade": "full",
            "last_verified_version": "2.1.0",
        },
        "enforcement": "none",
        "integration_base_oid": SHA_A,
        "cost": {"coverage": "controller_spawned_only"},
    }
    payload.update(over)
    return rec("run.created", payload, who=actor("human", host="claude", host_version="2.1.0",
                                                  session_id="sess-1", user={"uid": 1000}))


def policy_pinned(**over) -> dict:
    payload = {
        "max_attempts": 3,
        "max_plan_revs": 2,
        "review_rounds_max": 3,
        "max_plan_submissions": 5,
        "max_revisions": 3,
        "max_revision_acks": 2,
        "max_node_invocations": None,
        "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
        "verify": {"rerun_on_fail": 1},
        "changed_paths_max": 4096,
    }
    payload.update(over)
    return rec("policy.pinned", payload)


def stack(sid: str, root: str, *, depends_on=(), gates_always: bool = False) -> dict:
    return {
        "id": sid,
        "profile": "generic",
        "digest": DIGEST,
        "root": root,
        "provision_root": root,
        "depends_on": list(depends_on),
        "gates_always": gates_always,
        "selected_by": "explicit",
        "overrides_team": False,
        "ignored_overrides": [],
        "signals": [],
        "disagreement": None,
        "local_override_digest": None,
    }


def bundle_pinned(stacks: list[dict] | None = None, verify_stacks: str = "all") -> dict:
    payload = {
        "graph": {
            "id": "core-stage1",
            "version": 1,
            "digest_source": FIXTURE_COMPOSITION_DIGEST,
            "digest_expanded": CORE_STAGE1_EXPANDED,
            "treatment_digest": DIGEST,
            "subgraphs": {},
            "node_types": {},
            "prompts": {
                "prompts/work.md": WORK_PROMPT_DIGEST,
                "af-judge-rules.json": JUDGE_RULES_DIGEST,
            },
            "loader_format": "1",
            "source": None,
            "eval_status": "candidate",
            "selected_by": "explicit",
        },
        "team": None,
        "skills": {},
        "skills_placements": {},
        "profile": {
            "stacks": stacks if stacks is not None else [stack("default", ".")],
            "policy": {"verify": {"stacks": verify_stacks}, "require_gates": "warn",
                       "require_gates_reason": None},
            "detect_rules_digest": DIGEST,
            "stacks_declaration_digest": DIGEST,
            "effective_digest": DIGEST,
        },
    }
    return rec("bundle.pinned", payload)


def node_entered(invocation: str, path: str, kind: str, *, cause="start", task: str | None = None) -> dict:
    payload = {"invocation": invocation, "path": path, "kind": kind, "scope": "run",
               "cause": cause, "inputs": {}}
    if task is not None:
        payload["task"] = task
    return rec("node.entered", payload)


def edge_taken(from_inv: str, key: str, to_path: str, to_inv: str, cls: str = "forward", **extra) -> dict:
    payload = {"from_invocation": from_inv, "key": key, "facts": [], "to_path": to_path,
               "to_invocation": to_inv, "class": cls, "inputs": {}, "kit_version": KIT_VERSION}
    payload.update(extra)
    return rec("edge.taken", payload)


def attempt_reserved(task: str, attempt: int, cause: str = "initial", nonce: str = "n") -> dict:
    return rec("attempt.reserved", {"task": task, "attempt": attempt, "nonce": f"{nonce}{attempt}",
                                    "cause": cause}, task=task, attempt=attempt)


def worker_started(task: str, attempt: int) -> dict:
    return rec("worker.started", {"kind": "host", "pid": None, "start_time": None, "pgid": None},
               task=task, attempt=attempt,
               who=actor("worker", host="claude", host_version="2.1.0", session_id="sess-1"))


def worker_exited(task: str, attempt: int, cause: str = "completed") -> dict:
    return rec("worker.exited", {"exit_code": None, "cause": cause, "result_subtype": None,
                                 "num_turns": None, "duration_api_ms": None, "compactions": 0,
                                 "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}},
               task=task, attempt=attempt)


def provider_error(call_id: str, category: str = "overloaded", *, kind: str = "worker",
                   retry_after_s: int | None = None, task: str | None = "t1", attempt: int | None = 1) -> dict:
    return rec("provider.error", {"call_id": call_id, "kind": kind, "category": category,
                                  "retry_after_s": retry_after_s, "request_id": None,
                                  "observed_from": "result", "observed_at": "2026-10-27T00:00:00Z"},
               task=task, attempt=attempt)


def cost_call(call_id: str, *, kind: str = "worker", status: str = "observed", task: str | None = "t1",
              attempt: int | None = 1, node_invocation: str | None = None,
              model_requested: str | None = "claude-opus-5-5") -> dict:
    return rec("cost.call", {
        "call_id": call_id, "kind": kind, "model_requested": model_requested,
        "model_observed": "claude-opus-5-5", "fallback": None, "kit_version": KIT_VERSION,
        "effort": None, "input_tokens": 10, "cache_creation_input_tokens": None,
        "cache_read_input_tokens": None, "output_tokens": 5, "usd": None, "status": status,
        "attempt": attempt, "node_invocation": node_invocation, "started": None, "ended": None,
    }, task=task, attempt=attempt)


def task_failed(task: str, attempt: int, cause: str = "max_turns") -> dict:
    return rec("task.failed", {"cause": cause}, task=task, attempt=attempt)


def evidence_tree(target: str, changed: list[str], *, truncated: bool = False, base: str = SHA_A) -> dict:
    paths = sorted(set(changed), key=lambda p: p.encode("utf-8"))
    digest = hashlib.sha256(b"\0".join(p.encode("utf-8") for p in paths)).hexdigest()
    return rec("evidence.tree", {"sha": target, "clean": True, "diff": {"base_oid": base, "target_oid": target},
                                 "changed_paths": paths, "changed_paths_digest": digest,
                                 "changed_paths_truncated": truncated})


def evidence_verify(sha: str, result: str = "green", *, tree_hash: str | None = None) -> dict:
    return rec("evidence.verify", {"sha": sha, "tree_hash": tree_hash or sha, "result": result, "reason": None,
                                   "stack_id": None, "flaky": False, "rerun_seq": None})


def evidence_command(argv: list[str], exit_code: int | None, *, task: str = "t1", attempt: int = 1,
                     host: str = "claude") -> dict:
    return rec("evidence.command", {
        "argv": argv, "cwd": ".", "exit_code": exit_code,
        "exit_source": "payload" if exit_code is not None else "none",
        "host_reported_success": True if exit_code is None else None, "source": "hook",
        "started": "2026-10-27T00:00:00Z", "ended": "2026-10-27T00:00:01Z", "attempt": attempt,
        "actor": {"kind": "host", "session": "sess-1", "agent_id": None},
        "argv_redacted": False, "argv_sha256": DIGEST,
    }, task=task, attempt=attempt, who=actor("worker", host=host, session_id="sess-1"))


def run_blocked(reason: str, **detail) -> dict:
    payload = {"reason": reason}
    payload.update(detail)
    return rec("run.blocked", payload)


AUTHORIZED = {"kind": "human", "channel": "chat", "session_id": "sess-1", "turn_ref": None}
RECORDED = {"kind": "agent", "session_id": "sess-1", "host": "claude"}


def conversation_records() -> list[dict]:
    """R11 records: spec baseline, observed delta, confirmation, revision plan, item approval."""
    item = {"spec_id": "S1", "requirement": "adds a flag", "verifier": {"kind": "test", "target": "test_flag"}}
    return [
        rec("spec.baselined", {"rev": 1, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                               "artifact_digest": DIGEST, "items": [item]}),
        rec("plan.validated", {"rev": 1, "cause": "initial", "spec_rev": 1,
                               "tasks": [{"task_id": "t1", "def_digest": DIGEST, "unchanged_from_rev": None}]}),
        rec("spec.observed", {"observation_seq": 1, "artifact_digest": DIGEST, "delta_digest": DIGEST,
                              "items": [{"kind": "modified", "spec_id": "S1", "requirement_before": "adds a flag",
                                         "requirement_after": "adds two flags",
                                         "verifier": {"kind": "test", "target": "test_flag"}}],
                              "secret_shaped": False}),
        rec("spec.delta_confirmed", {"rev": 2, "supersedes_rev": 1,
                                     "items": [{"kind": "modified", "spec_id": "S1",
                                                "requirement_before": "adds a flag",
                                                "requirement_after": "adds two flags",
                                                "verifier": {"kind": "test", "target": "test_flag"}}],
                                     "delta_digest": DIGEST, "artifact_digest": DIGEST,
                                     "authorized_by": AUTHORIZED, "recorded_by": RECORDED},
            who=actor("agent", host="claude", session_id="sess-1")),
        rec("plan.validated", {"rev": 2, "cause": "revision", "spec_rev": 2,
                               "tasks": [{"task_id": "t1", "def_digest": DIGEST, "unchanged_from_rev": None}]}),
        rec("approval.spec_item", {"spec_id": "S1", "item_digest": DIGEST, "spec_rev": 2,
                                   "authorized_by": AUTHORIZED, "recorded_by": RECORDED},
            who=actor("agent", host="claude", session_id="sess-1")),
        rec("spec.observed", {"observation_seq": 2, "artifact_digest": DIGEST, "delta_digest": None, "items": [],
                              "secret_shaped": False}),
    ]


SPEC_ITEM = {"spec_id": "S1", "requirement": "adds a flag", "verifier": {"kind": "test", "target": "test_flag"}}


def spec_baselined(items: list[dict] | None = None, rev: int = 1) -> dict:
    return rec("spec.baselined", {"rev": rev, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                                  "artifact_digest": DIGEST, "items": items if items is not None else [SPEC_ITEM]})


def plan_validated(rev: int = 1, spec_rev: int = 1, cause: str = "initial") -> dict:
    return rec("plan.validated", {"rev": rev, "cause": cause, "spec_rev": spec_rev,
                                  "tasks": [{"task_id": "t1", "def_digest": DIGEST, "unchanged_from_rev": None}]})


def to_work(items: list[dict] | None = None) -> list[dict]:
    """The core-stage1 transitions spec → plan → work as the interpreter takes them."""
    return [
        node_entered("i1", "spec", "spec"),
        spec_baselined(items),
        edge_taken("i1", "baselined", "plan", "i2"),
        plan_validated(),
        edge_taken("i2", "validated", "work", "i3"),
    ]


def base_run(stacks: list[dict] | None = None, verify_stacks: str = "all", **policy) -> list[dict]:
    """run.created + pins + spec → plan → work of core-stage1 and attempt 1 of t1 (at `work`, i3)."""
    return [
        run_created(),
        policy_pinned(**policy),
        bundle_pinned(stacks, verify_stacks),
        *to_work(),
        attempt_reserved("t1", 1),
        worker_started("t1", 1),
    ]


def to_verify(sha: str, changed: list[str], *, truncated: bool = False) -> list[dict]:
    """The worker's committed tree and the work → verify edge (i3 → i4)."""
    return [evidence_tree(sha, changed, truncated=truncated), edge_taken("i3", "exited", "verify", "i4")]


def task_unknown(task: str, attempt: int, reason: str = "exit_unobserved") -> dict:
    return rec("task.unknown", {"reason": reason}, task=task, attempt=attempt)


def ws_lock_cleared(ws: str = "int-1", attempt: int = 1) -> dict:
    return rec("ws.lock_cleared", {"ws": ws, "path": "worktrees/int-1/index.lock", "mtime": 1761523200,
                                   "age_s": 45, "attempt": attempt})


def render_emitted(invocation: str = "i3", attempt: int | None = 1) -> dict:
    return rec("render.emitted", {
        "invocation": invocation, "attempt": attempt, "role": "worker", "render_digest": DIGEST,
        "prefix_digest": DIGEST, "suffix_digest": DIGEST, "prefix_bytes": 10, "suffix_bytes": 5,
        "est_tokens": 4, "placement": "user_message", "delivery": "offered", "channel": "continue_context",
        "render_ref": {"path": "runs/x/render/i3-1.md", "sha256": DIGEST},
        "prompt_ref": {"ref": "prompts/work.md", "sha256": DIGEST}, "skills": [],
        "budget": {"per_node_max": 100, "used": 4, "over": False}, "truncated": [],
        "kit_version": KIT_VERSION,
    })


def policy_override(key: str, value, *, effective: bool = True, authorized: bool = True) -> dict:
    payload = {"key": key, "value": value, "source": "user", "effective": effective}
    if authorized:
        payload["authorized_by"] = AUTHORIZED
        payload["recorded_by"] = RECORDED
    return rec("policy.override", payload)
