"""Single managed run, stop-order A' (docs/design/proposals/managed-stop-order.md §3 A', §7 item 5).

After the fix the supervisor writes ``provider.error``* -> ``cost.call`` -> ``worker.exited`` -> ``managed.stopped`` (the
stop receipt is the commit marker). The single path's `collect` refuses, without any record, a generation whose worker
reported a provider error, so a supervisor death must leave either no stop (Unknown) or the errors together with the stop.
The worker is a *claude* fixture (only the Claude adapter observes `provider.error` from stdout); no model is called.
Messages carry only counts, kinds, exit codes and booleans: never ledger payloads, key names or paths.
"""
from __future__ import annotations
import signal
import subprocess
from pathlib import Path
import install_helpers as ih
import managed_helpers as mh
import start_helpers as sh

ERROR = '''
def error(kind):
    print(json.dumps({"type": "result", "subtype": "success", "is_error": True, "error": kind}), flush=True)
'''
W1 = ERROR + mh.FINISH + '\nerror("overloaded")\n'

CLOSERS = ("managed.applied", "managed.collected", "task.failed", "task.unknown", "task.published")


def need(ok: bool, message: str) -> None:
    if not ok:
        raise AssertionError(message)


def setup(af_bin: Path, tmp_path: Path):
    provider = sh.write(tmp_path / "provider", mh.PROVIDER)
    provider.chmod(0o755)
    rp = sh.setup(af_bin, tmp_path, files={"worker.py": mh.PRELUDE + W1}, install_args=("--toolchain", f"claude={provider}"))
    body, _ = sh.ok_start(rp, "--managed", "--profile", "generic", "--model", "worker=claude:claude-sonnet-5-5", "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    need(sh.cont(rp, run).returncode == 0, "first continue failed")
    need(sh.submit_plan(rp, run, sh.plan_body()).returncode == 0, "plan submit failed")
    need(sh.report(sh.cont(rp, run))["decision"] == {"decision": "spawn"}, "run is not at spawn")
    return rp, body


def die_at(af_bin: Path, tmp_path: Path, seam: dict[str, str]):
    rp, body = setup(af_bin, tmp_path)
    process = subprocess.Popen([str(rp.binary), "run-tasks", "--run", body["run"], "--provider", "claude"], cwd=rp.leader,
                               env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), **seam}),
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)
    process.communicate(timeout=60)
    need(process.returncode == -signal.SIGKILL, f"the supervisor must die at the seam, exit {process.returncode}")
    return rp, body


def count(rp, body, kind: str) -> int:
    return len(mh.records(rp, body, kind))


def abort_only(rp, body) -> None:
    row = next(r for r in sh.report(sh.af(rp, "status", "--run", body["run"]))["runs"] if r["run"] == body["run"])
    need(row["decision"] == {"decision": "blocked", "reason": "unknown_unresolved"}, "decision is unknown_unresolved: False")
    need(row["recovery"]["class"] == "abort_only", "recovery is abort_only: False")


def test_a_supervisor_that_dies_right_after_the_stop_receipt_leaves_every_error_and_continue_applies_nothing(af_bin: Path, tmp_path: Path):
    rp, body = die_at(af_bin, tmp_path, {"AF_TEST_KILL_AFTER": "managed.stopped"})
    need(count(rp, body, "managed.stopped") == 1, f"precondition: {count(rp, body, 'managed.stopped')} managed.stopped, expected 1")
    need(count(rp, body, "provider.error") == 1, f"{count(rp, body, 'provider.error')} provider.error records, expected 1 (the stop receipt is written last)")
    need(count(rp, body, "worker.exited") == 1, f"{count(rp, body, 'worker.exited')} worker.exited records, expected 1")
    before = {r["type"]: count(rp, body, r["type"]) for r in sh.records(rp, body["run"]) if r["type"] in CLOSERS}
    continued = sh.cont(rp, body["run"])
    need(continued.returncode != 0, f"continue exit {continued.returncode}, expected non-zero (Unknown)")
    # The single path prints its Unknown on stderr (no report on stdout).
    need("unknown_unresolved" in continued.stderr, f"continue stderr names unknown_unresolved: {'unknown_unresolved' in continued.stderr}")
    collected = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(collected.returncode == 2, f"run-tasks --collect exit {collected.returncode}, expected 2 (Unknown)")
    need(count(rp, body, "managed.applied") == 0, f"{count(rp, body, 'managed.applied')} managed.applied records, expected 0")
    after = {k: count(rp, body, k) for k in CLOSERS}
    need(after == {k: before.get(k, 0) for k in CLOSERS}, "a close record was appended by the follow-ups: True")
    need(count(rp, body, "provider.error") == 1, "the follow-ups changed the provider.error count")
    abort_only(rp, body)


def test_a_supervisor_that_dies_after_the_first_provider_error_leaves_no_stop_and_applies_nothing(af_bin: Path, tmp_path: Path):
    rp, body = die_at(af_bin, tmp_path, {"AF_TEST_KILL_AFTER": "provider.error"})
    need(count(rp, body, "provider.error") == 1, f"precondition: {count(rp, body, 'provider.error')} provider.error, expected 1")
    need(count(rp, body, "managed.stopped") == 0, f"{count(rp, body, 'managed.stopped')} managed.stopped records, expected 0 (the stop receipt is written last)")
    need(count(rp, body, "managed.applied") == 0, f"{count(rp, body, 'managed.applied')} managed.applied records, expected 0")
    collected = sh.af(rp, "run-tasks", "--collect", "--run", body["run"])
    need(collected.returncode == 2, f"run-tasks --collect exit {collected.returncode}, expected 2 (Unknown)")
    need(count(rp, body, "managed.applied") == 0, "managed.applied appeared after collect: True")
    abort_only(rp, body)
