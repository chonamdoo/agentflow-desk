from __future__ import annotations

import fcntl
import json
import os
import signal
import subprocess
import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness

FAKE_WORKER = Path(__file__).resolve().parent / "fake_worker.py"
HUMAN_ENV = {"AF_HUMAN_SURFACE": "1"}


def _merged_env(overrides: dict[str, str | None] | None = None) -> dict[str, str | None]:
    merged = harness.inherited_test_env(overrides)
    if overrides and overrides.get("AF_TEST_DISABLE"):
        outer = os.environ.get("AF_TEST_DISABLE", "")
        parts: list[str] = []
        for chunk in (outer, overrides["AF_TEST_DISABLE"] or ""):
            for tok in chunk.split(","):
                tok = tok.strip()
                if tok and tok not in parts:
                    parts.append(tok)
        merged["AF_TEST_DISABLE"] = ",".join(parts)
    return merged


def _run_af(
    repo: harness.RepoContext,
    args: list[str],
    *,
    binary: Path | None = None,
    env: dict[str, str | None] | None = None,
    timeout: float = 60.0,
) -> subprocess.CompletedProcess[str]:
    merged = _merged_env({**HUMAN_ENV, **(env or {})})
    return harness.run_af_env(
        args,
        cwd=repo.path,
        state_root=repo.state_root,
        home=repo.home,
        binary=binary or repo.binary,
        env=merged,
        timeout=timeout,
    )


def _setup_multi_repos(
    tmp_path: Path,
    names: tuple[str, ...],
    *,
    binary: Path,
) -> tuple[Path, Path, dict[str, harness.RepoContext]]:
    home = tmp_path / "home"
    state = tmp_path / "state"
    home.mkdir(parents=True, exist_ok=True)
    state.mkdir(parents=True, exist_ok=True)
    repos: dict[str, harness.RepoContext] = {}
    for name in names:
        ctx = harness.new_repo(
            tmp_path / name,
            home=home,
            state_root=state,
            binary=binary,
        )
        add = _run_af(ctx, ["project", "add"])
        assert add.returncode == 0, add.stdout + add.stderr
        repos[name] = ctx
    init = _run_af(next(iter(repos.values())), ["scope", "init"])
    assert init.returncode == 0, init.stdout + init.stderr
    return home, state, repos


def _start_run(
    repo: harness.RepoContext,
    origin: str,
    *,
    binary: Path | None = None,
    env: dict[str, str | None] | None = None,
) -> harness.RunResult:
    merged = _merged_env({**HUMAN_ENV, **(env or {})})
    return harness.start_run(
        repo,
        origin=origin,
        binary=binary or repo.binary,
        env=merged,
    )


def _start_args(repo: harness.RepoContext, origin: str) -> list[str]:
    spec_file = repo.path.parent / ".af-hold-spec.md"
    if not spec_file.exists():
        spec_file.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return [
        "start",
        "--composition",
        harness.DEFAULT_COMPOSITION,
        "--origin",
        origin,
        "--spec",
        str(spec_file),
    ]


def _spawn_worker(
    repo: harness.RepoContext,
    run_id: str,
    *,
    attempt: int = 1,
    binary: Path | None = None,
) -> tuple[subprocess.Popen[str], Path]:
    status_file = repo.path / f".worker-status-{run_id}-{attempt}.jsonl"
    args = [
        "scope",
        "exec",
        "--run",
        run_id,
        "--role",
        "worker",
        "--attempt",
        str(attempt),
        "--stdio",
        "pipe",
        "--status-file",
        str(status_file),
        "--",
        sys.executable,
        str(FAKE_WORKER),
        "--sleep",
        "300",
    ]
    proc = harness.popen_af_env(
        args,
        cwd=repo.path,
        state_root=repo.state_root,
        home=repo.home,
        binary=binary or repo.binary,
        env=_merged_env(HUMAN_ENV),
    )
    deadline = time.monotonic() + 15.0
    while time.monotonic() < deadline:
        if status_file.exists() and '"admitted"' in status_file.read_text(encoding="utf-8"):
            return proc, status_file
        if proc.poll() is not None:
            out, err = proc.communicate()
            raise AssertionError(f"worker exited early rc={proc.returncode}: {out}\n{err}")
        time.sleep(0.05)
    proc.kill()
    raise AssertionError(f"worker was not admitted within 15s for run {run_id}")


def _cleanup_proc(proc: subprocess.Popen[str] | None) -> None:
    if proc is None:
        return
    if proc.poll() is None:
        try:
            os.kill(proc.pid, signal.SIGCONT)
        except OSError:
            pass
        try:
            proc.kill()
        except OSError:
            pass
    try:
        proc.wait(timeout=3.0)
    except (subprocess.TimeoutExpired, OSError):
        pass


def _read_global_control_records(state_root: Path) -> list[dict]:
    path = state_root / "control.jsonl"
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _read_run_records(common: Path, run_id: str) -> list[dict]:
    path = common / "agent-flow" / "runs" / run_id / "ledger.jsonl"
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]


def _wait_for_aborted(common: Path, run_id: str, timeout_s: float = 30.0) -> list[dict]:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        recs = _read_run_records(common, run_id)
        if any(r.get("type") == "run.aborted" for r in recs):
            return recs
        time.sleep(0.2)
    raise AssertionError(f"run {run_id} did not reach run.aborted within {timeout_s}s")


def _wait_for_drained(state_root: Path, gen: int, timeout_s: float = 30.0) -> None:
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        recs = _read_global_control_records(state_root)
        if any(r.get("type") == "hold.drained" and r["payload"].get("gen") == gen for r in recs):
            return
        time.sleep(0.2)
    raise AssertionError(f"hold.drained gen={gen} not recorded within {timeout_s}s")


def test_global_pause_stops_all_repos(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=af)
    r_a = _start_run(repos["repo_a"], "card:a1")
    r_b = _start_run(repos["repo_b"], "card:b1")
    assert r_a.run_id and r_b.run_id
    w_a, _ = _spawn_worker(repos["repo_a"], r_a.run_id)
    w_b, _ = _spawn_worker(repos["repo_b"], r_b.run_id)
    try:
        res = _run_af(repos["repo_a"], ["hold", "--global", "--pause"])
        assert res.returncode == 0, res.stdout + res.stderr
        body = json.loads(res.stdout)
        assert body["hold"] == "pause" and body["scope"] == "global" and body["drained"] is True

        w_a.wait(timeout=15)
        w_b.wait(timeout=15)

        for name in ("repo_a", "repo_b"):
            st = _run_af(repos[name], _start_args(repos[name], f"card:{name}-blocked"))
            assert st.returncode == 2, st.stdout + st.stderr
            assert "on_hold" in (st.stdout + st.stderr)

            rid = r_a.run_id if name == "repo_a" else r_b.run_id
            ex = _run_af(
                repos[name],
                [
                    "scope",
                    "exec",
                    "--run",
                    rid,
                    "--role",
                    "worker",
                    "--attempt",
                    "1",
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                ],
            )
            assert ex.returncode == 2, ex.stdout + ex.stderr
            assert "on_hold" in (ex.stdout + ex.stderr)

        board_all = json.loads(_run_af(repos["repo_a"], ["status", "--all", "--board"]).stdout)
        assert board_all["global"]["hold"]["mode"] == "pause"
        assert board_all["global"]["hold"]["drained"] is True
        assert any(r.get("type") == "hold.drained" for r in _read_global_control_records(state))

        unreg = harness.new_repo(
            tmp_path / "repo_unregistered",
            home=repos["repo_a"].home,
            state_root=state,
            binary=af,
        )
        unreg_board = json.loads(_run_af(unreg, ["status", "--board"]).stdout)
        assert unreg_board["project"]["registered"] is False
        assert unreg_board["control"]["hold"] is None
    finally:
        _cleanup_proc(w_a)
        _cleanup_proc(w_b)


def test_global_clear_restores(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, _, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=af)
    r_a = _start_run(repos["repo_a"], "card:a1")
    r_b = _start_run(repos["repo_b"], "card:b1")
    assert r_a.run_id and r_b.run_id

    assert _run_af(repos["repo_a"], ["hold", "--global", "--pause"]).returncode == 0
    clr = _run_af(repos["repo_a"], ["hold", "--global", "--clear"])
    assert clr.returncode == 0, clr.stdout + clr.stderr
    assert json.loads(clr.stdout)["cleared"] is True

    for name, rid in (("repo_a", r_a.run_id), ("repo_b", r_b.run_id)):
        board = json.loads(_run_af(repos[name], ["status", "--board"]).stdout)
        assert board["control"]["hold"] is None
        run_row = next(r for r in board["runs"] if r["run"] == rid)
        assert run_row["desired"] == "live"
        w, _ = _spawn_worker(repos[name], rid)
        _cleanup_proc(w)


def test_global_cancel_aborts_all(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=af)
    r_a = _start_run(repos["repo_a"], "card:a1")
    r_b = _start_run(repos["repo_b"], "card:b1")
    assert r_a.run_id and r_b.run_id
    w_a, _ = _spawn_worker(repos["repo_a"], r_a.run_id)
    w_b, _ = _spawn_worker(repos["repo_b"], r_b.run_id)
    try:
        res = _run_af(repos["repo_a"], ["hold", "--global", "--cancel"])
        assert res.returncode == 0, res.stdout + res.stderr
        w_a.wait(timeout=15)
        w_b.wait(timeout=15)

        for name, rid in (("repo_a", r_a.run_id), ("repo_b", r_b.run_id)):
            recs = _wait_for_aborted(repos[name].common, rid)
            aborted = [r for r in recs if r.get("type") == "run.aborted"]
            assert aborted and aborted[-1]["payload"].get("cause") == "hold", aborted

        _wait_for_drained(state, 1)
        clr = _run_af(repos["repo_a"], ["hold", "--global", "--clear"])
        assert clr.returncode == 0, clr.stdout + clr.stderr
    finally:
        _cleanup_proc(w_a)
        _cleanup_proc(w_b)


def test_global_hold_waits_for_inflight_start(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a",), binary=seam)
    repo_a = repos["repo_a"]
    fault_log = tmp_path / "fault.log"

    starter = harness.popen_af_env(
        _start_args(repo_a, "card:inflight"),
        cwd=repo_a.path,
        state_root=repo_a.state_root,
        home=repo_a.home,
        binary=seam,
        env=_merged_env(
            {
                **HUMAN_ENV,
                "AF_TEST_FAULT": "start.final_checked:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }
        ),
    )
    hold_proc: subprocess.Popen[str] | None = None
    try:
        hit = harness.wait_fault(fault_log, "start.final_checked", timeout=15.0)
        hold_proc = harness.popen_af_env(
            ["hold", "--global", "--pause"],
            cwd=repo_a.path,
            state_root=repo_a.state_root,
            home=repo_a.home,
            binary=seam,
            env=_merged_env({**HUMAN_ENV, "AF_TEST_DISABLE": "lock_evidence,timer,global_guard"}),
        )
        harness.wait_until(
            lambda: (
                any(r.get("type") == "hold.set" for r in _read_global_control_records(state)),
                "waiting for hold.set",
            ),
            timeout_s=10.0,
            interval_s=0.05,
        )
        time.sleep(1.5)
        assert hold_proc.poll() is None, "hold --global exited before in-flight starter released control.lock"
        assert not any(
            r.get("type") == "hold.drained" for r in _read_global_control_records(state)
        ), "hold.drained was recorded before in-flight starter finished"

        os.kill(hit.pid, signal.SIGCONT)
        out_s, err_s = starter.communicate(timeout=20)
        assert starter.returncode == 0, out_s + err_s
        created_run = json.loads(out_s.splitlines()[0])["run"]

        out_h, err_h = hold_proc.communicate(timeout=30)
        assert hold_proc.returncode == 0, out_h + err_h
        _wait_for_drained(state, 1)

        ex = _run_af(
            repo_a,
            [
                "scope",
                "exec",
                "--run",
                created_run,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--",
                sys.executable,
                "-c",
                "pass",
            ],
            binary=seam,
        )
        assert ex.returncode == 2 and "on_hold" in (ex.stdout + ex.stderr)

        after = _run_af(repo_a, _start_args(repo_a, "card:after-drain"), binary=seam)
        assert after.returncode == 2 and "on_hold" in (after.stdout + after.stderr)
    finally:
        _cleanup_proc(starter)
        _cleanup_proc(hold_proc)


def test_global_hold_cancel_survives_crash_and_clear(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b", "repo_c"), binary=seam)
    runs = {k: _start_run(repos[k], f"card:{k}1", binary=seam) for k in ("repo_a", "repo_b", "repo_c")}

    killed = _run_af(
        repos["repo_a"],
        ["hold", "--global", "--cancel"],
        binary=seam,
        env={
            "AF_TEST_FAULT": "hold.recorded:kill",
            "AF_TEST_DISABLE": "timer,global_guard",
        },
    )
    assert killed.returncode != 0

    refused = _run_af(
        repos["repo_a"],
        ["hold", "--global", "--clear"],
        binary=seam,
        env={"AF_TEST_DISABLE": "timer,global_guard"},
    )
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert "hold_unfulfilled" in (refused.stdout + refused.stderr)

    doc_all = json.loads(_run_af(repos["repo_a"], ["doctor", "--all"], binary=seam).stdout)
    assert doc_all["global"]["unfulfilled"], doc_all["global"]

    rec = _run_af(repos["repo_a"], ["reconcile", "--all"], binary=seam)
    assert rec.returncode == 0, rec.stdout + rec.stderr
    for k in ("repo_a", "repo_b", "repo_c"):
        rid = runs[k].run_id
        assert rid
        _wait_for_aborted(repos[k].common, rid)
    _wait_for_drained(state, 1)

    clr = _run_af(repos["repo_a"], ["hold", "--global", "--clear"], binary=seam)
    assert clr.returncode == 0, clr.stdout + clr.stderr


def test_stuck_repo_does_not_block_others(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=seam)
    r_a = _start_run(repos["repo_a"], "card:a1", binary=seam)
    r_b = _start_run(repos["repo_b"], "card:b1", binary=seam)
    assert r_a.run_id and r_b.run_id

    lock_path = repos["repo_a"].common / "agent-flow" / "control.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+") as handle:
        fcntl.flock(handle.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        try:
            res = _run_af(
                repos["repo_b"],
                ["hold", "--global", "--cancel"],
                binary=seam,
                env={
                    "AF_TEST_DISABLE": "lock_evidence,timer,global_guard",
                    "AF_TEST_LOCK_DEADLINE_S": "1",
                },
            )
            assert res.returncode == 4, res.stdout + res.stderr
            body = json.loads(res.stdout)
            assert body["drained"] is False
            assert body["pending"]
            assert not any(
                r.get("type") == "hold.drained" for r in _read_global_control_records(state)
            )
            _wait_for_aborted(repos["repo_b"].common, r_b.run_id)
        finally:
            fcntl.flock(handle.fileno(), fcntl.LOCK_UN)


def _spawn_role_scope(
    repo: harness.RepoContext,
    role: str,
    project: str,
    *,
    binary: Path | None = None,
) -> tuple[subprocess.Popen[str], Path]:
    status_file = repo.path.parent / f".role-status-{role}-{project}.jsonl"
    args = [
        "scope",
        "exec",
        "--role",
        role,
        "--project",
        project,
        "--stdio",
        "pipe",
        "--status-file",
        str(status_file),
        "--",
        sys.executable,
        str(FAKE_WORKER),
        "--sleep",
        "300",
    ]
    proc = harness.popen_af_env(
        args,
        cwd=repo.path,
        state_root=repo.state_root,
        home=repo.home,
        binary=binary or repo.binary,
        env=_merged_env(HUMAN_ENV),
    )
    deadline = time.monotonic() + 15.0
    while time.monotonic() < deadline:
        if status_file.exists() and '"admitted"' in status_file.read_text(encoding="utf-8"):
            return proc, status_file
        if proc.poll() is not None:
            out, err = proc.communicate()
            raise AssertionError(f"role {role}/{project} exited early rc={proc.returncode}: {out}\n{err}")
        time.sleep(0.05)
    proc.kill()
    raise AssertionError(f"role {role}/{project} was not admitted within 15s")


def _has_grade_a_scope(state_root: Path) -> bool:
    scope_json = state_root / "scope.json"
    if sys.platform != "linux" or not scope_json.is_file():
        return False
    try:
        data = json.loads(scope_json.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return False
    return data.get("grade") == "A" and bool(data.get("root"))


def test_repo_and_global_hold_combine(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, _, repos = _setup_multi_repos(tmp_path, ("repo_a",), binary=af)
    repo_a = repos["repo_a"]
    r_a = _start_run(repo_a, "card:a1", binary=af)
    assert r_a.run_id

    set_repo = _run_af(repo_a, ["hold", "--pause"], binary=af)
    assert set_repo.returncode == 0, set_repo.stdout + set_repo.stderr

    gh = _run_af(repo_a, ["hold", "--global", "--cancel"], binary=af)
    assert gh.returncode == 0, gh.stdout + gh.stderr
    _wait_for_aborted(repo_a.common, r_a.run_id)

    clr = _run_af(repo_a, ["hold", "--global", "--clear"], binary=af)
    assert clr.returncode == 0, clr.stdout + clr.stderr

    board = json.loads(_run_af(repo_a, ["status", "--board"], binary=af).stdout)
    assert board["control"]["hold"]["scope"] == "repo"
    assert board["control"]["hold"]["mode"] == "pause"

    blocked = _run_af(repo_a, _start_args(repo_a, "card:still-held"), binary=af)
    assert blocked.returncode == 2 and "on_hold" in (blocked.stdout + blocked.stderr)


def test_global_hold_ends_role_scopes(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=af)
    r_a = _start_run(repos["repo_a"], "card:role-a")
    r_b = _start_run(repos["repo_b"], "card:role-b")
    assert r_a.run_id and r_b.run_id
    w_a, _ = _spawn_worker(repos["repo_a"], r_a.run_id)
    w_b, _ = _spawn_worker(repos["repo_b"], r_b.run_id)
    role_procs: list[subprocess.Popen[str]] = []
    pids: dict[str, str] = {}
    try:
        for name, ctx in repos.items():
            pids[name] = json.loads(_run_af(ctx, ["status", "--board"]).stdout)["project"]["id"]
        if _has_grade_a_scope(state):
            pm_a, _ = _spawn_role_scope(repos["repo_a"], "pm", pids["repo_a"], binary=af)
            pm_b, _ = _spawn_role_scope(repos["repo_b"], "pm", pids["repo_b"], binary=af)
            orch, _ = _spawn_role_scope(repos["repo_a"], "orchestrator", "global", binary=af)
            role_procs.extend([pm_a, pm_b, orch])

        res = _run_af(repos["repo_a"], ["hold", "--global", "--pause"])
        assert res.returncode == 0, res.stdout + res.stderr
        w_a.wait(timeout=15)
        w_b.wait(timeout=15)
        for rp in role_procs:
            rp.wait(timeout=15)

        board_all = json.loads(_run_af(repos["repo_a"], ["status", "--all", "--board"]).stdout)
        assert board_all["global"]["hold"]["mode"] == "pause"
        assert board_all["global"]["roles"] == []
        assert not (state / "scopes" / "role-orchestrator-global").exists()
        for pid_hex in pids.values():
            assert not (state / "scopes" / f"role-pm-{pid_hex}").exists()

        if _has_grade_a_scope(state):
            relaunch = _run_af(
                repos["repo_a"],
                [
                    "scope",
                    "exec",
                    "--role",
                    "orchestrator",
                    "--project",
                    "global",
                    "--",
                    sys.executable,
                    "-c",
                    "pass",
                ],
                binary=af,
            )
            assert relaunch.returncode == 2, relaunch.stdout + relaunch.stderr
            assert "on_hold" in (relaunch.stdout + relaunch.stderr)
    finally:
        for rp in role_procs:
            _cleanup_proc(rp)
        _cleanup_proc(w_a)
        _cleanup_proc(w_b)


def test_global_hold_requires_human(tmp_path: Path) -> None:
    af = harness.default_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a",), binary=af)
    repo_a = repos["repo_a"]

    in_leaf = _run_af(
        repo_a,
        ["hold", "--global", "--pause"],
        env={"AF_SCOPE_LEAF": "worker-1", "AF_RUN": "0196f3a0-1111-7222-8333-888888888888"},
    )
    assert in_leaf.returncode == 2, in_leaf.stdout + in_leaf.stderr

    in_pm = _run_af(
        repo_a,
        ["hold", "--global", "--pause"],
        env={"AF_ROLE": "pm"},
    )
    assert in_pm.returncode == 2, in_pm.stdout + in_pm.stderr

    in_orch = _run_af(
        repo_a,
        ["hold", "--global", "--pause"],
        env={"AF_ROLE": "orchestrator"},
    )
    assert in_orch.returncode == 2, in_orch.stdout + in_orch.stderr

    if _has_grade_a_scope(state):
        pid_hex = json.loads(_run_af(repo_a, ["status", "--board"]).stdout)["project"]["id"]
        run_a = _start_run(repo_a, "card:req-human")
        assert run_a.run_id
        for cmd in (
            [
                "scope",
                "exec",
                "--role",
                "pm",
                "--project",
                pid_hex,
                "--",
                str(af),
                "hold",
                "--global",
                "--pause",
            ],
            [
                "scope",
                "exec",
                "--role",
                "orchestrator",
                "--project",
                "global",
                "--",
                str(af),
                "hold",
                "--global",
                "--pause",
            ],
            [
                "scope",
                "exec",
                "--run",
                run_a.run_id,
                "--role",
                "worker",
                "--attempt",
                "1",
                "--",
                str(af),
                "hold",
                "--global",
                "--pause",
            ],
        ):
            scoped = _run_af(repo_a, cmd, binary=af)
            assert scoped.returncode == 2, scoped.stdout + scoped.stderr

    assert not any(r.get("type") == "hold.set" for r in _read_global_control_records(state))


def test_global_guard_reaches_other_repos(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b", "repo_c"), binary=seam)
    runs = {k: _start_run(repos[k], f"card:{k}1", binary=seam) for k in ("repo_a", "repo_b", "repo_c")}

    killed = _run_af(
        repos["repo_a"],
        ["hold", "--global", "--cancel"],
        binary=seam,
        env={
            "AF_TEST_FAULT": "hold.recorded:kill",
            "AF_TEST_DISABLE": "timer,global_guard",
        },
    )
    assert killed.returncode != 0

    trigger = _run_af(
        repos["repo_a"],
        ["reconcile", "--run", runs["repo_a"].run_id or ""],
        binary=seam,
        env={"AF_TEST_DISABLE": "timer"},
    )
    assert trigger.returncode in (0, 4), trigger.stdout + trigger.stderr

    for k in ("repo_b", "repo_c"):
        rid = runs[k].run_id
        assert rid
        recs = _wait_for_aborted(repos[k].common, rid, timeout_s=30.0)
        aborted = [r for r in recs if r.get("type") == "run.aborted"]
        assert aborted and aborted[-1]["payload"].get("cause") == "hold"
    _wait_for_drained(state, 1, timeout_s=30.0)


def test_clear_requires_drained(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a",), binary=seam)
    repo_a = repos["repo_a"]
    existing = _start_run(repo_a, "card:existing", binary=seam)
    assert existing.run_id
    fault_log = tmp_path / "fault-clear.log"

    starter = harness.popen_af_env(
        _start_args(repo_a, "card:inflight2"),
        cwd=repo_a.path,
        state_root=repo_a.state_root,
        home=repo_a.home,
        binary=seam,
        env=_merged_env(
            {
                **HUMAN_ENV,
                "AF_TEST_FAULT": "start.final_checked:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            }
        ),
    )
    try:
        hit = harness.wait_fault(fault_log, "start.final_checked", timeout=15.0)
        killed = _run_af(
            repo_a,
            ["hold", "--global", "--cancel"],
            binary=seam,
            env={
                "AF_TEST_FAULT": "hold.first_pass:kill",
                "AF_TEST_DISABLE": "global_guard,timer,lock_evidence",
            },
        )
        assert killed.returncode != 0
        _wait_for_aborted(repo_a.common, existing.run_id)

        refused = _run_af(
            repo_a,
            ["hold", "--global", "--clear"],
            binary=seam,
            env={"AF_TEST_DISABLE": "global_guard,timer,lock_evidence"},
        )
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert "hold_unfulfilled" in (refused.stdout + refused.stderr)

        os.kill(hit.pid, signal.SIGCONT)
        out_s, err_s = starter.communicate(timeout=20)
        assert starter.returncode == 0, out_s + err_s
        inflight_run = json.loads(out_s.splitlines()[0])["run"]

        rec = _run_af(repo_a, ["reconcile", "--all"], binary=seam)
        assert rec.returncode == 0, rec.stdout + rec.stderr
        _wait_for_aborted(repo_a.common, inflight_run)
        _wait_for_drained(state, 1)

        clr = _run_af(repo_a, ["hold", "--global", "--clear"], binary=seam)
        assert clr.returncode == 0, clr.stdout + clr.stderr
    finally:
        _cleanup_proc(starter)


def test_global_cancel_covers_paused_runs(tmp_path: Path) -> None:
    seam = harness.seam_af_bin()
    _, state, repos = _setup_multi_repos(tmp_path, ("repo_a", "repo_b"), binary=seam)
    r_b = _start_run(repos["repo_b"], "card:b-paused", binary=seam)
    assert r_b.run_id
    paused = _run_af(repos["repo_b"], ["pause", "--run", r_b.run_id], binary=seam)
    assert paused.returncode == 0, paused.stdout + paused.stderr

    killed = _run_af(
        repos["repo_a"],
        ["hold", "--global", "--cancel"],
        binary=seam,
        env={
            "AF_TEST_FAULT": "hold.recorded:kill",
            "AF_TEST_DISABLE": "timer,global_guard",
        },
    )
    assert killed.returncode != 0

    refused = _run_af(
        repos["repo_a"],
        ["hold", "--global", "--clear"],
        binary=seam,
        env={"AF_TEST_DISABLE": "timer,global_guard"},
    )
    assert refused.returncode == 2 and "hold_unfulfilled" in (refused.stdout + refused.stderr)

    rec = _run_af(repos["repo_a"], ["reconcile", "--all"], binary=seam)
    assert rec.returncode == 0, rec.stdout + rec.stderr
    recs = _wait_for_aborted(repos["repo_b"].common, r_b.run_id)
    aborted = [r for r in recs if r.get("type") == "run.aborted"]
    assert aborted and aborted[-1]["payload"].get("cause") == "hold"
    _wait_for_drained(state, 1)

    clr = _run_af(repos["repo_a"], ["hold", "--global", "--clear"], binary=seam)
    assert clr.returncode == 0, clr.stdout + clr.stderr
