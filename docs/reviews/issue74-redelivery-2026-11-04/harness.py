#!/usr/bin/env python3
"""Disposable black-box experiment. Never writes to the product checkout.

An external logical command ID is intentionally NOT passed to af: current af
has no such option. The experiment tests the proposed dispatcher's retry contract,
not the documented interactive CLI's contract. No provider/model CLI is invoked.
"""
from __future__ import annotations

import argparse
import copy
import hashlib
import json
import os
from pathlib import Path
import platform
import sqlite3
import subprocess
import time

ROOT = Path(__file__).resolve().parent
MAIN_SHA = "76653a015ca33abbc706f0d6d2e417d46ed17531"
DEFAULT_BIN = ROOT / "build/x86_64-unknown-linux-musl/release/af"


def dump(path, value):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def read_ledger(path):
    return [json.loads(line) for line in Path(path).read_bytes().splitlines()]


def inspect_ledger(records):
    """Independent SHA/sequence checker; does not import af implementation."""
    previous = "0" * 64
    for seq, rec in enumerate(records, 1):
        assert rec["seq"] == seq, (seq, rec["seq"])
        assert rec["prev_hash"] == previous, seq
        unsealed = {k: v for k, v in rec.items() if k != "hash"}
        encoded = json.dumps(unsealed, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
        assert sha(encoded) == rec["hash"], seq
        previous = rec["hash"]
    reservations = [r for r in records if r["type"] == "attempt.reserved"]
    return {
        "record_count": len(records), "tail_hash": previous, "chain_valid": True,
        "attempts": [r["payload"]["attempt"] for r in reservations],
        "takeovers": [r["payload"]["attempt"] for r in reservations if r["payload"].get("cause") == "takeover"],
        "edges": [r["payload"] for r in records if r["type"] == "edge.taken"],
        "run_done": sum(r["type"] == "run.done" for r in records),
        "unobserved_cost_calls": sum(r["type"] == "cost.call" and r["payload"].get("status") == "unobserved" for r in records),
    }


class Case:
    def __init__(self, root, binary=DEFAULT_BIN):
        self.root = Path(root).resolve()
        self.root.mkdir(parents=True, exist_ok=False)
        self.home = self.root / "home"
        self.leader = self.root / "leader"
        self.home.mkdir()
        self.leader.mkdir()
        self.binary = Path(binary).resolve()
        self.env = {"PATH": "/usr/bin:/bin", "HOME": str(self.home), "LC_ALL": "C",
                    "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null",
                    "GIT_CONFIG_COUNT": "2", "GIT_CONFIG_KEY_0": "maintenance.auto", "GIT_CONFIG_VALUE_0": "false",
                    "GIT_CONFIG_KEY_1": "gc.auto", "GIT_CONFIG_VALUE_1": "0"}
        self.events = []
        self.index = 0

    def event(self, kind, **data):
        e = {"index": len(self.events), "kind": kind, "monotonic_ns": time.monotonic_ns(), **data}
        self.events.append(e)
        with (self.root / "events.jsonl").open("a") as f:
            f.write(json.dumps(e, ensure_ascii=False) + "\n")

    def command(self, label, argv, cwd=None, extra_env=None):
        self.index += 1
        prefix = self.root / "commands" / f"{self.index:03d}-{label}"
        prefix.parent.mkdir(exist_ok=True)
        env = {**self.env, **(extra_env or {})}
        begin = time.monotonic_ns()
        proc = subprocess.Popen(list(map(str, argv)), cwd=cwd or self.leader, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
        self.event("process_started", label=label, pid=proc.pid, argv=list(map(str, argv)))
        try:
            out, err = proc.communicate(timeout=60)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, 9)
            out, err = proc.communicate()
            prefix.with_suffix(".stdout").write_bytes(out)
            prefix.with_suffix(".stderr").write_bytes(err)
            raise
        try:
            os.kill(proc.pid, 0)
            reaped = False
        except ProcessLookupError:
            reaped = True
        result = {"argv": list(map(str, argv)), "cwd": str(cwd or self.leader), "env": env,
                  "pid": proc.pid, "exit": proc.returncode, "reaped": reaped,
                  "elapsed_ns": time.monotonic_ns() - begin,
                  "stdout_sha256": sha(out), "stderr_sha256": sha(err)}
        prefix.with_suffix(".stdout").write_bytes(out)
        prefix.with_suffix(".stderr").write_bytes(err)
        dump(prefix.with_suffix(".json"), result)
        self.event("process_exited", label=label, exit=proc.returncode, reaped=reaped)
        return subprocess.CompletedProcess(argv, proc.returncode, out.decode(), err.decode())

    def git(self, *args, cwd=None):
        r = self.command("git", ["git", *args], cwd=cwd)
        assert r.returncode == 0, r.stderr
        return r.stdout.strip()

    def setup(self, spec=False):
        self.git("init", "-q", "-b", "main")
        (self.leader / "README.md").write_text("Disposable command redelivery experiment.\n")
        (self.leader / "pyproject.toml").write_text('[project]\nname = "probe"\nversion = "0.0.0"\n')
        (self.leader / "uv.lock").write_text("version = 1\n")
        self.git("add", ".")
        self.git("-c", "user.name=experiment", "-c", "user.email=experiment@example.invalid",
                 "commit", "-qm", "fixture")
        r = self.command("install", [self.binary, "install", "--ci"])
        assert r.returncode == 0, r.stdout + r.stderr
        self.installed = self.leader / ".git/agent-flow/kit/bin/af"
        args = ["start", "--composition", "core-stage1"]
        if spec:
            path = self.root / "spec.md"
            path.write_text("- S1: the change works (verify: manual)\n")
            args += ["--spec", str(path)]
        r = self.execute("start", args)
        assert r.returncode == 0, r.stdout + r.stderr
        body = json.loads(r.stdout.splitlines()[0])
        self.run = body["run"]
        self.ws = Path(body["ws"]["path"])
        self.run_root = self.leader / ".git/agent-flow/runs" / self.run
        self.ledger = self.run_root / "ledger.jsonl"
        self.takeover_args = ["continue", "--worktree", "int-" + self.run, "--take-over"]
        self.continue_args = ["continue", "--run", self.run]
        if spec:
            self.git("add", "-f", ".agent-flow/spec.md", cwd=self.ws)
            self.git("-c", "user.name=worker", "-c", "user.email=worker@example.invalid",
                     "commit", "-qm", "spec", cwd=self.ws)
        dump(self.root / "case.json", {"run": self.run, "ws": str(self.ws), "ledger": str(self.ledger),
              "binary": str(self.installed), "binary_sha256": sha(self.installed.read_bytes()),
              "source_sha": MAIN_SHA, "seed": "none; explicit deterministic event schedule; UUID/nonces generated by real af",
              "model_cli": None, "external_service": None, "principal": "ci", "provider_spawns": 0})
        self.snapshot("before")
        return self

    def execute(self, label, args, extra_env=None):
        return self.command(label, [self.installed, *args], extra_env=extra_env)

    def snapshot(self, name):
        dest = self.root / "snapshots" / name
        dest.mkdir(parents=True)
        data = self.ledger.read_bytes()
        (dest / "ledger.jsonl").write_bytes(data)
        view = inspect_ledger(read_ledger(self.ledger))
        dump(dest / "view.json", view)
        inventory = []
        for base, label in ((self.run_root, "run"), (self.ws, "workspace")):
            for p in sorted(base.rglob("*")):
                if p.is_symlink():
                    inventory.append({"path": label + "/" + str(p.relative_to(base)), "symlink": os.readlink(p)})
                elif p.is_file():
                    b = p.read_bytes()
                    inventory.append({"path": label + "/" + str(p.relative_to(base)), "size": len(b), "sha256": sha(b),
                                      "mode": oct(p.stat().st_mode & 0o777)})
        dump(dest / "files.json", inventory)
        dump(dest / "git.json", {"leader_head": self.git("rev-parse", "HEAD"),
                                  "leader_status": self.git("status", "--porcelain"),
                                  "workspace_head": self.git("rev-parse", "HEAD", cwd=self.ws),
                                  "workspace_status": self.git("status", "--porcelain", cwd=self.ws)})
        self.event("snapshot", name=name, view=view)
        return view

    def finish(self):
        r = self.execute("replay", ["replay", "--run", self.run])
        assert r.returncode == 0, r.stdout + r.stderr
        assert json.loads(r.stdout)["verdict"] == "reproduced", r.stdout
        result = self.snapshot("final")
        assert result["run_done"] == 0, "This fixture never reaches completion; done is a violation"
        return result


def oracle(case_root, expected_takeovers=None, expected_edges=None):
    root = Path(case_root)
    before = read_ledger(root / "snapshots/before/ledger.jsonl")
    after = read_ledger(root / "snapshots/final/ledger.jsonl")
    view = inspect_ledger(after)
    assert after[:len(before)] == before, "append-only violated"
    failures = []
    if expected_takeovers is not None and len(view["takeovers"]) != expected_takeovers:
        failures.append("logical_command_effect_count")
    if expected_edges is not None and len(view["edges"]) != expected_edges:
        failures.append("unrequested_next_action")
    if view["run_done"]:
        failures.append("contract_false_done")
    leader_before = json.loads((root / "snapshots/before/git.json").read_text())
    leader_after = json.loads((root / "snapshots/final/git.json").read_text())
    if (leader_before["leader_head"], leader_before["leader_status"]) != (leader_after["leader_head"], leader_after["leader_status"]):
        failures.append("leader_changed")
    return {"failures": failures, "view": view, "contract_false_done": bool(view["run_done"]),
            "outcome_false_complete": None, "outcome_reason": "No business task completed in this boundary fixture"}


def takeover_case(root, name, mode):
    c = Case(root / name).setup()
    logical = "command-001"
    c.event("dispatch", logical_command=logical, delivery=1)
    seam = {"kill_before": {"AF_TEST_KILL_BEFORE": "attempt.reserved"},
            "kill_after": {"AF_TEST_KILL_AFTER": "attempt.reserved"}}.get(mode)
    one = c.execute("delivery-1", c.takeover_args, seam)
    assert one.returncode == (-9 if seam else 0), one.stdout + one.stderr
    first = c.snapshot("after-first")
    if mode != "normal":
        c.event("ack_missing", logical_command=logical, reason="SIGKILL" if seam else "response discarded after successful af exit")
        c.event("dispatch", logical_command=logical, delivery=2)
        two = c.execute("delivery-2", c.takeover_args)
        assert two.returncode == 0, two.stdout + two.stderr
        c.snapshot("after-retry")
    final = c.finish()
    result = oracle(c.root, expected_takeovers=1)
    expected = [] if mode in ("normal", "kill_before") else ["logical_command_effect_count"]
    assert result["failures"] == expected, result
    result.update({"case": name, "fault": mode, "first_takeovers": first["takeovers"], "final_takeovers": final["takeovers"],
                   "false_block": False, "human_recovery_actions": 0})
    dump(c.root / "result.json", result)
    return result


def plain_case(root, name, delayed=False, distinct=False):
    c = Case(root / name).setup(spec=True)
    c.event("dispatch", logical_command="resume-001", delivery=1)
    one = c.execute("delivery-1", c.continue_args)
    assert one.returncode == 0, one.stdout + one.stderr
    first = c.snapshot("after-first")
    c.event("ack", received=distinct, logical_command="resume-001")
    if delayed:
        plan = c.root / "plan.json"
        dump(plan, {"schema": 1, "spec_rev": 1, "tasks": [{"task_id": "t1", "title": "the work", "criteria": ["S1"], "write_scope": ["**"]}]})
        submitted = c.execute("independent-plan-submit", ["plan", "submit", str(plan), "--run", c.run])
        assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        c.snapshot("after-plan-submit")
    c.event("dispatch", logical_command="resume-002" if distinct else "resume-001", delivery=1 if distinct else 2)
    two = c.execute("delivery-2", c.continue_args)
    assert two.returncode == 0, two.stdout + two.stderr
    c.finish()
    result = oracle(c.root, expected_edges=len(first["edges"]) + (1 if distinct else 0))
    expected = ["unrequested_next_action"] if delayed and not distinct else []
    assert result["failures"] == expected, result
    result.update({"case": name, "first_edges": first["edges"], "same_stdout": one.stdout == two.stdout,
                   "false_block": False, "human_recovery_actions": 0})
    dump(c.root / "result.json", result)
    return result


def cache_case(root, name, lose_before_receipt=False):
    """Test-only sqlite response cache; explicitly NOT the proposed production A."""
    c = Case(root / name).setup()
    dbfile = c.root / "dispatcher.sqlite"
    conn = sqlite3.connect(dbfile)
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=FULL")
    conn.execute("CREATE TABLE receipt (id TEXT PRIMARY KEY, response TEXT NOT NULL)")
    conn.commit()
    first = c.execute("delivery-1", c.takeover_args)
    assert first.returncode == 0
    if not lose_before_receipt:
        conn.execute("INSERT INTO receipt VALUES (?, ?)", ("command-001", first.stdout))
        conn.commit()
    c.snapshot("after-first")
    # Archive actual SQLite + WAL bytes while the connection is still open.
    for p in c.root.glob("dispatcher.sqlite*"):
        target = c.root / "db-after-loss" / p.name
        target.parent.mkdir(exist_ok=True)
        target.write_bytes(p.read_bytes())
    dump(c.root / "db-after-loss/rows.json", list(conn.execute("SELECT * FROM receipt")))
    c.event("ack_missing", reason="injected cache-write omission" if lose_before_receipt else "response dropped after cache commit")
    conn.close()
    conn = sqlite3.connect(dbfile)
    row = conn.execute("SELECT response FROM receipt WHERE id=?", ("command-001",)).fetchone()
    if row:
        c.event("receipt_replayed", response_sha256=sha(row[0].encode()))
        response = row[0]
    else:
        c.event("receipt_absent_retry")
        second = c.execute("delivery-2", c.takeover_args)
        assert second.returncode == 0
        response = second.stdout
    conn.close()
    c.finish()
    result = oracle(c.root, expected_takeovers=1)
    assert result["failures"] == (["logical_command_effect_count"] if lose_before_receipt else []), result
    result.update({"case": name, "same_response": response == first.stdout, "false_block": False,
                   "human_recovery_actions": 0, "test_double": "SQLite response cache; no product daemon exists"})
    dump(c.root / "result.json", result)
    return result


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    dump(args.out / "environment.json", {"platform": platform.platform(), "python": platform.python_version(),
         "sqlite": sqlite3.sqlite_version, "binary": str(DEFAULT_BIN), "binary_sha256": sha(DEFAULT_BIN.read_bytes()),
         "source_sha": MAIN_SHA, "seed": None, "schedule": "explicit sequential barriers; no random scheduler"})
    results = [takeover_case(args.out, "takeover-" + mode, mode) for mode in ("normal", "ack_loss", "kill_before", "kill_after")]
    results += [plain_case(args.out, "plain-immediate"), plain_case(args.out, "plain-delayed", True), plain_case(args.out, "plain-two-distinct", True, True)]
    results += [cache_case(args.out, "cache-ack-loss"), cache_case(args.out, "cache-pre-receipt-loss", True)]
    dump(args.out / "results.json", results)
    print(json.dumps([{k:r[k] for k in ("case", "failures")} for r in results], indent=2))


if __name__ == "__main__":
    main()
