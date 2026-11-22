from __future__ import annotations

from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import uuid

import pytest

from afdesk import harness
from afdesk.matrix import scenario


UNIT = "afdesk-root.service"
FAKE_WORKER = Path(__file__).with_name("fake_worker.py").resolve()


def _real_systemd_unit_path() -> Path:
    res = subprocess.run(
        ["systemctl", "--user", "show-environment"],
        capture_output=True,
        text=True,
    )
    if res.returncode == 0:
        xdg = None
        home = None
        for line in res.stdout.splitlines():
            if line.startswith("XDG_CONFIG_HOME=") and line.split("=", 1)[1]:
                xdg = Path(line.split("=", 1)[1])
            elif line.startswith("HOME=") and line.split("=", 1)[1]:
                home = Path(line.split("=", 1)[1])
        cfg = xdg or (home / ".config" if home is not None else None)
        if cfg is not None:
            return cfg / "systemd" / "user" / "afdesk-root.service"
    return Path.home() / ".config" / "systemd" / "user" / "afdesk-root.service"


def _systemctl(*args: str):
    return _run_cmd(["systemctl", "--user", *args])


def _unit_value(property_name: str) -> str:
    return _systemctl("show", UNIT, "-p", property_name, "--value").stdout.strip()


def _unit_state() -> tuple[str, str]:
    return (
        _systemctl("is-enabled", UNIT).stdout.strip(),
        _systemctl("is-active", UNIT).stdout.strip(),
    )


@pytest.fixture(autouse=True)
def _restore_delegate_service():
    _require_systemd_user()
    unit_path = _real_systemd_unit_path()
    enabled, active = _unit_state()
    assert active in {"active", "inactive", "unknown", ""}, (enabled, active)
    if active == "active":
        keeper = _unit_value("MainPID")
        group = _unit_value("ControlGroup")
        assert keeper.isdigit() and int(keeper) > 0 and group.startswith("/user.slice/")
        service = Path("/sys/fs/cgroup") / group.lstrip("/")
        members = {
            pid
            for procs in service.rglob("cgroup.procs")
            for pid in procs.read_text().split()
        }
        assert members == {keeper}, f"existing {UNIT} has other processes: {members}"
        _assert_ok(_systemctl("stop", UNIT))

    unit_path.parent.mkdir(parents=True, exist_ok=True)
    wants = unit_path.parent / "default.target.wants" / UNIT
    had_wants = os.path.lexists(wants)
    had_wants_dir = wants.parent.is_dir()
    with tempfile.TemporaryDirectory(dir=unit_path.parent) as backup_dir:
        backup = Path(backup_dir) / UNIT
        if os.path.lexists(unit_path):
            unit_path.rename(backup)
        try:
            yield
        finally:
            stopped = _systemctl("stop", UNIT) if os.path.lexists(unit_path) else None
            unit_path.unlink(missing_ok=True)
            if os.path.lexists(backup):
                backup.rename(unit_path)
            if not had_wants:
                wants.unlink(missing_ok=True)
                if not had_wants_dir and wants.parent.is_dir() and not any(wants.parent.iterdir()):
                    wants.parent.rmdir()
            _assert_ok(_systemctl("daemon-reload"))
            if active == "active":
                _assert_ok(_systemctl("start", UNIT))
            elif _unit_state()[1] == "failed":
                _assert_ok(_systemctl("reset-failed", UNIT))
            if stopped is not None:
                assert stopped.returncode == 0 or (
                    stopped.returncode == 5 and "not loaded" in stopped.stderr.lower()
                ), f"rc={stopped.returncode}: {stopped.stdout}{stopped.stderr}"
            assert _unit_state() == (enabled, active)


def _require_systemd_user():
    if sys.platform != "linux":
        pytest.fail("Linux with systemd user session is required for test_delegate.py")
    res = subprocess.run(["systemctl", "--user", "is-system-running"], capture_output=True, text=True)
    if res.returncode != 0 and "running" not in res.stdout and "degraded" not in res.stdout:
        pytest.fail(f"systemd user manager is not active: rc={res.returncode} {res.stdout} {res.stderr}")


def _delegate_env(tmp_path: Path):
    xdg_state = tmp_path / "xdg-state"
    state_root = xdg_state / "agent-flow"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(xdg_state),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    env["XDG_RUNTIME_DIR"] = os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}")
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    return state_root, home, env


def _run_cmd(cmd, env=None, cwd=None, timeout=30.0):
    return subprocess.run(
        cmd,
        env=env,
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def _assert_ok(result):
    assert result.returncode == 0, f"rc={result.returncode}: {result.stdout}{result.stderr}"
    return result


def _init_delegate(af_bin: Path, env: dict, cwd: Path) -> Path:
    result = _assert_ok(_run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=cwd))
    return Path(json.loads(result.stdout)["root"])


def _systemd_literal_option() -> list[str]:
    version = _assert_ok(_run_cmd(["systemd-run", "--version"])).stdout.split()[1]
    return ["--expand-environment=no"] if int(version) >= 254 else []


@contextmanager
def _login_scope(argv: list[str], env: dict, cwd: Path):
    unit = f"afdesk-login-{uuid.uuid4().hex}.scope"
    cmd = [
        "sudo", "-n", "systemd-run", "--system", "--scope", "--quiet", "--collect",
        "--description=Agent Flow test login",
        f"--unit={unit}", f"--slice=user-{os.getuid()}.slice", *_systemd_literal_option(), "--",
        "setpriv", "--reuid", str(os.getuid()), "--regid", str(os.getgid()), "--init-groups",
        "env", "-i", *(f"{key}={value}" for key, value in env.items()), *argv,
    ]
    proc = subprocess.Popen(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        yield proc, unit
    finally:
        try:
            if proc.poll() is None:
                _run_cmd(["sudo", "-n", "systemctl", "stop", unit], timeout=10)
                try:
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    killed = _run_cmd(["sudo", "-n", "kill", "-KILL", "--", str(proc.pid)], timeout=5)
                    if proc.poll() is None:
                        _assert_ok(killed)
                    proc.wait(timeout=5)
        finally:
            if proc.stdout is not None:
                proc.stdout.close()
            if proc.stderr is not None:
                proc.stderr.close()


def _run_login(argv: list[str], env: dict, cwd: Path, *, timeout: float = 45):
    with _login_scope(argv, env, cwd) as (proc, unit):
        stdout, stderr = proc.communicate(timeout=timeout)
        return subprocess.CompletedProcess(proc.args, proc.returncode, stdout, stderr), unit


def _scope_exec(af_bin: Path, run: str, *argv: str) -> list[str]:
    return [str(af_bin), "scope", "exec", "--run", run, "--role", "worker", "--attempt", "1", "--stdio", "pipe", "--", *argv]


def _pid_group(pid: int) -> str:
    return next(
        line.removeprefix("0::")
        for line in Path(f"/proc/{pid}/cgroup").read_text().splitlines()
        if line.startswith("0::")
    )


def _assert_worker_joined(proc, worker: dict, leaf: Path):
    assert proc.poll() is None
    expected = "/" + str(leaf.relative_to("/sys/fs/cgroup"))
    members = {int(pid) for pid in (leaf / "cgroup.procs").read_text().split()}
    assert set(worker["all_pids"]).issubset(members), (worker, members)
    for pid in worker["all_pids"]:
        assert not harness.p1a_members_dead([pid])[0], f"worker {pid} exited early"
        assert _pid_group(pid) == expected


def test_init_delegate_writes_fixed_root(tmp_path: Path):
    af_bin = harness.default_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    spaced_bin = tmp_path / 'af path %i "quoted" ${HOME}'
    shutil.copy2(af_bin, spaced_bin)
    root_path = _init_delegate(spaced_bin, env, repo.path)

    data = json.loads((state_root / "scope.json").read_text("utf-8"))
    assert data["schema"] == 1
    assert data["grade"] == "A"
    group = _unit_value("ControlGroup")
    keeper = int(_unit_value("MainPID"))
    assert root_path == Path("/sys/fs/cgroup") / group.lstrip("/") / "afdesk"
    assert _pid_group(keeper) == f"{group}/keeper"
    assert Path(f"/proc/{keeper}/exe").resolve(strict=True) == spaced_bin
    assert _unit_value("KillMode") == "control-group"

    doc_res = _run_cmd([str(af_bin), "doctor"], env=env, cwd=repo.path)
    assert doc_res.returncode in (0, 1), f"af doctor failed: {doc_res.stdout}{doc_res.stderr}"
    doc_json = json.loads(doc_res.stdout)
    warnings = doc_json["doctor"].get("warnings", [])
    assert not any("scope" in str(w).lower() for w in warnings), f"unexpected scope warnings: {warnings}"
    checks = doc_json["doctor"].get("checks", [])
    assert not any(
        c.get("severity") == "warning" and "scope" in str(c.get("id", "")).lower()
        for c in checks
    ), f"unexpected scope check warning: {checks}"
    scope_info = doc_json["doctor"]["scope"]
    assert scope_info["grade"] == "A"
    assert scope_info["root"] == str(root_path)
    assert scope_info["can_freeze"] is True
    assert scope_info["can_kill"] is True
    assert scope_info["lock_evidence"] is True
    assert scope_info["containment"] == "landlock"


def _cross_session_run(tmp_path: Path, af_bin: Path, *, disable: bool):
    state_root, home, env = _delegate_env(tmp_path)
    if disable:
        env["AF_TEST_DISABLE"] = "fixed_root"
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    init = [str(af_bin), "scope", "init", "--delegate"]
    spec = tmp_path / "spec.md"
    spec.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    report = tmp_path / "session-1.json"
    worker_report = tmp_path / "worker.json"
    request = str(uuid.uuid4())
    start = [
        str(af_bin), "start", "--spec", str(spec), "--composition", harness.DEFAULT_COMPOSITION,
        "--request-id", request, "--origin", "card:delegate-two-sessions",
    ]
    first_script = (
        "import json, os, pathlib, subprocess\n"
        f"config = json.loads(subprocess.check_output({init!r}, text=True))\n"
        f"board = json.loads(subprocess.check_output({[str(af_bin), 'status', '--board']!r}, text=True))\n"
        f"started = [json.loads(line) for line in subprocess.check_output({start!r}, text=True).splitlines() if line.strip().startswith('{{')][-1]\n"
        "run = started['run']\n"
        "data = dict(pid=os.getpid(), group=pathlib.Path('/proc/self/cgroup').read_text(), root=config['root'], board=board, started=started)\n"
        f"pathlib.Path({str(report)!r}).write_text(json.dumps(data))\n"
        f"argv = {[str(af_bin), 'work', '--run']!r} + [run] + {['--', sys.executable, str(FAKE_WORKER), '--report', str(worker_report), '--setsid-children', '2', '--hold-index-lock', '--exit-after', '90']!r}\n"
        "os.execv(argv[0], argv)\n"
    )
    with _login_scope([sys.executable, "-c", first_script], env, repo.path) as (proc, session1):
        first = scenario.wait_report(report)
        root = Path(first["root"])
        run_id = first["started"]["run"]
        worktree = Path(first["started"]["ws"]["path"])
        scope = root / f"run-{run_id}"
        abort_args = [str(af_bin), "abort", "--run", run_id]
        try:
            worker = scenario.wait_report(worker_report)
            _assert_worker_joined(proc, worker, scope / "worker-1")
            assert Path(f"/proc/{worker['pid']}/cwd").resolve() == worktree
            index_lock = Path(worker["index_lock"])
            assert index_lock.is_file()
            board_args = [str(af_bin), "status", "--board"]
            second_script = (
                "import json, pathlib, subprocess\n"
                f"subprocess.run({init!r}, check=True, stdout=subprocess.DEVNULL)\n"
                f"board = json.loads(subprocess.check_output({board_args!r}, text=True))\n"
                f"abort = subprocess.run({abort_args!r}, capture_output=True, text=True)\n"
                "print(json.dumps(dict(group=pathlib.Path('/proc/self/cgroup').read_text(), board=board, "
                "rc=abort.returncode, stdout=abort.stdout, stderr=abort.stderr)))\n"
            )
            second_result, session2 = _run_login([sys.executable, "-c", second_script], env, repo.path)
            second = json.loads(_assert_ok(second_result).stdout)
            assert first["group"].strip() == f"0::/user.slice/user-{os.getuid()}.slice/{session1}"
            assert second["group"].strip() == f"0::/user.slice/user-{os.getuid()}.slice/{session2}"
            assert session1 != session2
            assert second["rc"] == 0, second
            proc.wait(timeout=10)
            checks = [
                ("P1a", harness.p1a_members_dead(worker["all_pids"], scope)),
                ("P1b", harness.p1b_scope_and_cwd_clear(root, run_id, worktree)),
                ("P2", harness.p2_no_residue(
                    repo.common, state_root, run_id, leader=repo.path,
                    index_lock=index_lock, index_lock_existed=True,
                )),
                ("P3", harness.p3_ledger_aborted(af_bin, repo.path, repo.common, run_id, state_root=state_root, home=home)),
            ]
            for name, (ok, why) in checks:
                assert ok, f"{name}: {why}"
            assert first["board"]["scope"]["root"] == str(root)
            assert second["board"]["scope"]["root"] == str(root), "different roots across login sessions"
        finally:
            _run_cmd(abort_args, env=env, cwd=repo.path)


def test_two_login_sessions_same_root(tmp_path: Path):
    _cross_session_run(tmp_path / "fixed", harness.default_af_bin(), disable=False)
    with pytest.raises(AssertionError, match="different roots across login sessions"):
        _cross_session_run(tmp_path / "unfixed", harness.seam_af_bin(), disable=True)


def test_worker_joins_from_login_shell(tmp_path: Path):
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    root = _init_delegate(af_bin, env, repo.path)
    for disabled, binary in [(False, af_bin), (True, seam_bin)]:
        run = harness.start_run(repo, origin=f"card:login-shell-work-{disabled}", env=env)
        assert run.run_id is not None
        leaf = root / f"run-{run.run_id}" / "worker-1"
        report = tmp_path / f"worker-{disabled}.json"
        cmd = [
            str(binary), "work", "--run", run.run_id, "--", sys.executable, str(FAKE_WORKER),
            "--report", str(report), "--exit-after", "30",
        ]
        fault_log = tmp_path / "no-reexec.log"
        attempt_env = {**env, "AF_TEST_DISABLE": "reexec", "AF_TEST_FAULT_LOG": str(fault_log)} if disabled else env
        with _login_scope(cmd, attempt_env, repo.path) as (proc, _unit):
            try:
                if disabled:
                    stdout, stderr = proc.communicate(timeout=15)
                    assert proc.returncode == 1, (stdout, stderr)
                    points = {line.split()[0] for line in fault_log.read_text().splitlines()}
                    assert "scope.locked" in points and not points.intersection({"reexec", "scope.joined", "scope.admitted"}), points
                    assert not report.exists()
                    members = leaf / "cgroup.procs"
                    assert not members.exists() or not members.read_text().strip()
                else:
                    worker = scenario.wait_report(report)
                    _assert_worker_joined(proc, worker, leaf)
            finally:
                _assert_ok(_run_cmd([str(af_bin), "abort", "--run", run.run_id], env=env, cwd=repo.path))
                proc.wait(timeout=10)


def test_reexec_once(tmp_path: Path):
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    unscoped = harness.start_run(repo, origin="card:no-scope", env=env)
    assert unscoped.run_id is not None
    status_file = tmp_path / "unscoped-status"
    unscoped_cmd = _scope_exec(seam_bin, unscoped.run_id, "true")
    unscoped_cmd[11:11] = ["--status-file", str(status_file)]
    no_bus = {key: value for key, value in env.items() if key not in ("DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR")}
    result, _unit = _run_login(unscoped_cmd, no_bus, repo.path)
    assert result.returncode == 78, (result.stdout, result.stderr)
    assert json.loads(status_file.read_text()) == {"scope": "refused", "code": "no_scope"}
    _assert_ok(_run_cmd([str(af_bin), "abort", "--run", unscoped.run_id], env=env, cwd=repo.path))

    root = _init_delegate(af_bin, env, repo.path)
    run = harness.start_run(repo, origin="card:reexec-once", env=env)
    assert run.run_id is not None
    fault_log = tmp_path / "fault.log"
    report = tmp_path / "literal.json"
    literal = ["--flags", "${AF_LITERAL}", "", "with spaces", "$$"]
    probe = (
        "import json, os, pathlib, sys, time\n"
        f"pathlib.Path({str(report)!r}).write_text(json.dumps(dict(pid=os.getpid(), all_pids=[os.getpid()], args=sys.argv[1:])))\n"
        "time.sleep(30)\n"
    )
    cmd = _scope_exec(seam_bin, run.run_id, sys.executable, "-c", probe, *literal)
    with _login_scope(cmd, {**env, "AF_TEST_FAULT_LOG": str(fault_log), "AF_LITERAL": "expanded"}, repo.path) as (proc, _unit):
        try:
            worker = scenario.wait_report(report)
            _assert_worker_joined(proc, worker, root / f"run-{run.run_id}" / "worker-1")
            assert worker["args"] == literal
            lines = [line.split() for line in fault_log.read_text().splitlines()]
            reexec = [(idx, row[1]) for idx, row in enumerate(lines) if row[0] == "reexec"]
            assert len(reexec) == 1, lines
            locked = next((idx, row[1]) for idx, row in enumerate(lines) if row[0] == "scope.locked")
            assert reexec[0][0] < locked[0] and reexec[0][1] == locked[1], lines
            transient = Path(_pid_group(int(locked[1]))).name
            description = _assert_ok(_systemctl("show", transient, "-p", "Description", "--value"))
            assert description.stdout.strip() == "agent-flow scope"
        finally:
            _assert_ok(_run_cmd([str(af_bin), "abort", "--run", run.run_id], env=env, cwd=repo.path))
            proc.wait(timeout=10)


def test_worker_cannot_reach_user_manager_by_env(tmp_path: Path):
    seam_bin = harness.seam_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=seam_bin, state_root=state_root, home=home)
    _init_delegate(seam_bin, env, repo.path)
    run = harness.start_run(repo, origin="card:worker-env", env=env)
    assert run.run_id is not None
    probe = (
        "import json, os, pathlib, subprocess, uuid\n"
        "runtime = pathlib.Path(os.environ['XDG_RUNTIME_DIR'])\n"
        "empty = runtime.is_dir() and not any(runtime.iterdir())\n"
        "if empty: (runtime / 'worker-marker').touch()\n"
        f"ctl = subprocess.run({['systemctl', '--user', 'status', UNIT]!r}, capture_output=True)\n"
        "unit = 'afdesk-env-probe-' + uuid.uuid4().hex\n"
        "launch = subprocess.run(['systemd-run', '--user', '--collect', '--unit', unit, 'true'], capture_output=True)\n"
        "print(json.dumps(dict(path=str(runtime), empty=empty, dbus='DBUS_SESSION_BUS_ADDRESS' in os.environ, ctl=ctl.returncode, launch=launch.returncode)))\n"
    )
    runtime_dirs = set()
    for disabled in [False, False, True]:
        if disabled:
            attempt_env = {**env, "AF_TEST_DISABLE": "worker_env"}
        else:
            attempt_env = {
                "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent/afdesk-probe-bus",
                **env,
            }
        result, _unit = _run_login(_scope_exec(seam_bin, run.run_id, sys.executable, "-c", probe), attempt_env, repo.path)
        observed = json.loads(_assert_ok(result).stdout.splitlines()[-1])
        if disabled:
            assert observed["ctl"] == observed["launch"] == 0, observed
            assert not observed["empty"] and observed["path"] == env["XDG_RUNTIME_DIR"], observed
        else:
            assert observed["ctl"] != 0 and observed["launch"] != 0, observed
            assert observed["empty"] and not observed["dbus"], observed
            assert observed["path"] not in runtime_dirs, observed
            runtime_dirs.add(observed["path"])
    missing = {**env, "TMPDIR": str(tmp_path / "missing-parent")}
    result, _unit = _run_login(_scope_exec(seam_bin, run.run_id, "true"), missing, repo.path)
    assert result.returncode == 1 and "worker runtime directory" in result.stderr, result


def test_keeper_death_is_reboot(tmp_path: Path):
    af_bin = harness.default_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    root = _init_delegate(af_bin, env, repo.path)
    run = harness.start_run(repo, origin="card:keeper-reboot", env=env)
    assert run.run_id is not None
    scope = root / f"run-{run.run_id}"
    leaf = scope / "worker-1"
    group = _unit_value("ControlGroup")
    assert _unit_value("KillMode") == "control-group"

    def worker_command(report: Path):
        return _scope_exec(af_bin, run.run_id, sys.executable, str(FAKE_WORKER), "--report", str(report), "--setsid-children", "2", "--exit-after", "90")

    first = tmp_path / "before-reboot.json"
    with _login_scope(worker_command(first), env, repo.path) as (proc, _unit):
        worker = scenario.wait_report(first)
        _assert_worker_joined(proc, worker, leaf)
        keeper = int(_unit_value("MainPID"))
        assert _pid_group(keeper) == f"{group}/keeper"
        os.kill(keeper, signal.SIGKILL)
        harness.wait_until(lambda: harness.p1a_members_dead(worker["all_pids"], scope), timeout_s=15)
        proc.wait(timeout=15)

    def restarted():
        new_pid = int(_unit_value("MainPID") or "0")
        if new_pid in (0, keeper) or not root.is_dir():
            return False, f"keeper PID={new_pid}, root exists={root.is_dir()}"
        try:
            ready = _pid_group(new_pid) == f"{group}/keeper" and not leaf.exists()
        except (FileNotFoundError, ProcessLookupError):
            ready = False
        return ready, f"keeper PID={new_pid}, ready={ready}"

    harness.wait_until(restarted, timeout_s=15, interval_s=0.2)
    second = tmp_path / "after-reboot.json"
    with _login_scope(worker_command(second), env, repo.path) as (proc, _unit):
        try:
            new_worker = scenario.wait_report(second)
            _assert_worker_joined(proc, new_worker, leaf)
            assert set(new_worker["all_pids"]).isdisjoint(worker["all_pids"])
            assert json.loads((state_root / "scope.json").read_text())["root"] == str(root)
        finally:
            _assert_ok(_run_cmd([str(af_bin), "abort", "--run", run.run_id], env=env, cwd=repo.path))
            proc.wait(timeout=10)


def test_matrix_run_column_as_user(tmp_path: Path):
    assert os.getuid() != 0, "K16 matrix must run as a regular user"
    af_bin = harness.default_af_bin()
    _state_root, _home, init_env = _delegate_env(tmp_path)
    root = _init_delegate(af_bin, init_env, tmp_path)
    matrix = Path(__file__).with_name("matrix") / "test_matrix_run.py"
    env = {
        **init_env,
        "AF_BIN": str(af_bin),
        "AF_SEAM_BIN": str(harness.seam_af_bin()),
        "AF_MATRIX_DELEGATED_ROOT": str(root),
    }
    res, _unit = _run_login(
        [sys.executable, "-m", "pytest", "-q", str(matrix.resolve()), "-k", "test_x"],
        env,
        Path(__file__).resolve().parents[2],
        timeout=1200,
    )
    _assert_ok(res)
