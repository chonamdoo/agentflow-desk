from __future__ import annotations

from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import uuid

import pytest

import install_helpers as ih
import managed_helpers as mh
from afdesk import harness
from afdesk.matrix import scenario


UNIT = "afdesk-root.service"
FAKE_WORKER = Path(__file__).with_name("fake_worker.py").resolve()


def _systemd_environment_path(value: bytes) -> Path | None:
    if value.startswith(b"$'") and value.endswith(b"'"):
        value = value[2:-1]
    elif value.startswith(b'"') and value.endswith(b'"'):
        value = value[1:-1]
    else:
        if value.startswith(b"'") and value.endswith(b"'"):
            value = value[1:-1]
        return Path(os.fsdecode(value)) if value.startswith(b"/") else None
    escapes = dict(zip(b"abfnrtveE\\'\"$\x60!", b"\a\b\f\n\r\t\v\x1b\x1b\\'\"$\x60!"))

    def unescape(match: re.Match[bytes]) -> bytes:
        token = match[1]
        if token.startswith(b"x") and len(token) == 3:
            return bytes([int(token[1:], 16)])
        if len(token) == 3:
            return bytes([int(token, 8)])
        return bytes([escapes[token[0]]])

    decoded = re.sub(rb"\\(x[0-9a-fA-F]{2}|[0-3][0-7]{2}|.)", unescape, value)
    return Path(os.fsdecode(decoded)) if decoded.startswith(b"/") and b"\0" not in decoded else None


def _real_systemd_unit_path() -> Path:
    res = subprocess.run(
        ["systemctl", "--user", "show-environment"],
        capture_output=True,
    )
    if res.returncode == 0:
        xdg = None
        home = None
        for line in res.stdout.split(b"\n"):
            if line.startswith(b"XDG_CONFIG_HOME="):
                xdg = _systemd_environment_path(line.split(b"=", 1)[1])
            elif line.startswith(b"HOME="):
                home = _systemd_environment_path(line.split(b"=", 1)[1])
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
    unit_path.parent.mkdir(parents=True, exist_ok=True)
    wants = unit_path.parent / "default.target.wants" / UNIT
    had_wants = os.path.lexists(wants)
    had_wants_dir = wants.parent.is_dir()
    backup_dir = Path(tempfile.mkdtemp(prefix=".afdesk-test-backup-", dir=unit_path.parent))
    backup = backup_dir / UNIT
    wants_backup = backup_dir / "wants"
    if os.path.lexists(unit_path):
        shutil.copy2(unit_path, backup, follow_symlinks=False)
    if had_wants:
        shutil.copy2(wants, wants_backup, follow_symlinks=False)
    (backup_dir / "state.json").write_text(json.dumps({"enabled": enabled, "active": active}))

    def restore_file(source: Path, target: Path):
        if os.path.lexists(source):
            target.parent.mkdir(parents=True, exist_ok=True)
            staging = backup_dir / f"restore-{source.name}"
            shutil.copy2(source, staging, follow_symlinks=False)
            staging.replace(target)
        else:
            target.unlink(missing_ok=True)

    def stop_test_unit():
        stopped = _systemctl("stop", UNIT)
        assert stopped.returncode == 0 or (
            stopped.returncode == 5 and "not loaded" in stopped.stderr.lower()
        ), f"rc={stopped.returncode}: {stopped.stdout}{stopped.stderr}"

    def restore_state():
        if active == "active":
            _assert_ok(_systemctl("start", UNIT))
        elif _unit_state()[1] == "failed":
            _assert_ok(_systemctl("reset-failed", UNIT))
        assert _unit_state() == (enabled, active)

    def restore_wants_dir():
        if not had_wants_dir and wants.parent.is_dir() and not any(wants.parent.iterdir()):
            wants.parent.rmdir()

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

    test_unit_installed = False
    try:
        if active == "active":
            _assert_ok(_systemctl("stop", UNIT))
        unit_path.unlink(missing_ok=True)
        wants.unlink(missing_ok=True)
        test_unit_installed = True
        yield
    finally:
        errors = []

        def attempt(action):
            try:
                action()
            except Exception as err:
                errors.append(err)

        if test_unit_installed and os.path.lexists(unit_path):
            attempt(stop_test_unit)
        attempt(lambda: restore_file(backup, unit_path))
        attempt(lambda: restore_file(wants_backup, wants))
        attempt(restore_wants_dir)
        attempt(lambda: _assert_ok(_systemctl("daemon-reload")))
        attempt(restore_state)
        if errors:
            raise ExceptionGroup(f"{UNIT} restoration errors. Backup: {backup_dir}", errors)
        shutil.rmtree(backup_dir)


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
def _login_scope(argv: list[str], env: dict, cwd: Path, *, transient: bool = True):
    unit = None
    cmd, launch_env = argv, env
    if transient:
        unit = f"run-{uuid.uuid4().hex}.scope"
        cmd = [
            "systemd-run", "--user", "--scope", "--quiet", "--collect",
            "--description=Agent Flow test login",
            f"--unit={unit}", *_systemd_literal_option(), "--",
            "env", "-i", *(f"{key}={value}" for key, value in env.items()), *argv,
        ]
        launch_env = None
    else:
        manager = Path(f"/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service")
        assert not Path(_pid_group(os.getpid())).is_relative_to(manager), "run pytest from a login shell outside the user manager"
    proc = subprocess.Popen(cmd, env=launch_env, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        yield proc, unit
    finally:
        try:
            if proc.poll() is None:
                try:
                    if unit is None:
                        proc.terminate()
                    else:
                        _run_cmd(["systemctl", "--user", "stop", unit], timeout=10)
                    proc.wait(timeout=2)
                except subprocess.TimeoutExpired:
                    proc.kill()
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
    assert data["delegated"] is True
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
            second_start = start.copy()
            second_start[second_start.index("--request-id") + 1] = str(uuid.uuid4())
            second_start[-1] = "card:delegate-second-session"
            probe = "import pathlib; print(pathlib.Path('/proc/self/cgroup').read_text().strip())"
            second_worker = _scope_exec(af_bin, "SECOND_RUN", sys.executable, "-c", probe)
            second_script = (
                "import json, pathlib, subprocess\n"
                f"config = json.loads(subprocess.check_output({init!r}, text=True))\n"
                f"board = json.loads(subprocess.check_output({board_args!r}, text=True))\n"
                f"abort = subprocess.run({abort_args!r}, capture_output=True, text=True)\n"
                "data = dict(group=pathlib.Path('/proc/self/cgroup').read_text(), board=board, "
                "rc=abort.returncode, stdout=abort.stdout, stderr=abort.stderr)\n"
                f"if abort.returncode == 0 and config['root'] == {str(root)!r}:\n"
                f"    started = [json.loads(line) for line in subprocess.check_output({second_start!r}, text=True).splitlines() if line.strip().startswith('{{')][-1]\n"
                "    run = started['run']\n"
                "    data['run'] = run\n"
                "    try:\n"
                f"        argv = [run if arg == 'SECOND_RUN' else arg for arg in {second_worker!r}]\n"
                "        data['worker_group'] = subprocess.check_output(argv, text=True).splitlines()[-1]\n"
                "    finally:\n"
                f"        subprocess.run({abort_args[:-1]!r} + [run], check=True, stdout=subprocess.DEVNULL)\n"
                "print(json.dumps(data))\n"
            )
            second_result, session2 = _run_login([sys.executable, "-c", second_script], env, repo.path)
            second = json.loads(_assert_ok(second_result).stdout)
            first_group, second_group = [
                Path(data["group"].strip().removeprefix("0::")) for data in (first, second)
            ]
            manager = Path(f"/user.slice/user-{os.getuid()}.slice/user@{os.getuid()}.service")
            assert first_group.is_relative_to(manager) and first_group.name == session1
            assert second_group.is_relative_to(manager) and second_group.name == session2
            assert first_group != second_group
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
            second_leaf = root / f"run-{second['run']}" / "worker-1"
            assert second["worker_group"] == f"0::/{second_leaf.relative_to('/sys/fs/cgroup')}"
        finally:
            _run_cmd(abort_args, env=env, cwd=repo.path)


def test_two_login_sessions_same_root(tmp_path: Path):
    assert os.getuid() != 0, "K16 sessions must run as a regular user"
    _cross_session_run(tmp_path / "fixed", harness.default_af_bin(), disable=False)
    with pytest.raises(AssertionError, match="different roots across login sessions"):
        _cross_session_run(tmp_path / "unfixed", harness.seam_af_bin(), disable=True)


def test_reconcile_preserves_live_managed_task(tmp_path: Path, monkeypatch):
    af_bin = harness.default_af_bin()
    _, _, delegate_env = _delegate_env(tmp_path / "delegate")
    manager_env = {
        key: value
        for key, value in delegate_env.items()
        if key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS")
    }
    original_env = ih.env

    def managed_env(home, extra=None, *, path="/usr/bin:/bin:/usr/local/bin"):
        return original_env(home, {**manager_env, **(extra or {})}, path=path)

    monkeypatch.setattr(ih, "env", managed_env)
    roots = []
    expected_paths = []

    def configure(repo):
        provider = tmp_path / "provider"
        resolved = _assert_ok(
            _run_cmd(
                [
                    str(repo.binary),
                    "tools",
                    "resolve",
                    "--af",
                    str(repo.binary),
                    "--claude",
                    str(provider),
                    "--codex",
                    str(provider),
                ],
                env=managed_env(repo.home),
                cwd=repo.leader,
            )
        )
        lock_doc = json.loads(resolved.stdout)
        expected_paths.append(lock_doc["path_env"])
        roots.append(_init_delegate(repo.binary, managed_env(repo.home), repo.leader))

    program = (
        "runtime = Path(os.environ['XDG_RUNTIME_DIR'])\n"
        "Path('ready.json').write_text(json.dumps(dict(pid=os.getpid(), path=os.environ['PATH'], "
        "runtime=str(runtime), empty=runtime.is_dir() and not any(runtime.iterdir()), "
        "dbus='DBUS_SESSION_BUS_ADDRESS' in os.environ)))\n"
        "time.sleep(90)\n"
    )
    repo, started = mh.setup(af_bin, tmp_path, program, configure=configure)
    root, = roots
    expected_path, = expected_paths
    assert isinstance(expected_path, str) and expected_path and expected_path != "/bin"
    run = started["run"]
    run_dir = repo.common / "agent-flow" / "runs" / run
    config = json.loads((run_dir / "scope.json").read_text())
    assert config["path_env"] == expected_path
    leaf = root / f"run-{run}" / "task-t1-1"
    runtime_parent = Path(started["ws"]["path"]).parent / f"task-{run}-t1-g1" / "scratch"
    runtime_parent.parent.mkdir()
    runtime_parent.touch()
    cmd = [str(repo.binary), "run-tasks", "--run", run, "--provider", "codex"]
    launch_env = managed_env(repo.home, path="/bin")
    refused, _ = _run_login(cmd, launch_env, repo.leader)
    assert refused.returncode != 0 and "scratch is not a directory" in refused.stderr, refused
    assert not mh.records(repo, started, "managed.allocated")
    runtime_parent.unlink()

    with _login_scope(cmd, launch_env, repo.leader) as (proc, _):
        try:
            allocation = mh.allocated(repo, started)
            worker = scenario.wait_report(Path(allocation["path"]) / "ready.json")
            pid = worker["pid"]
            worker["all_pids"] = [pid]
            _assert_worker_joined(proc, worker, leaf)
            assert worker["path"] == f"{repo.binary.parent}:{config['path_env']}"
            assert worker["empty"] and not worker["dbus"]
            assert Path(worker["runtime"]).parent == runtime_parent
            receipt_path = run_dir / "scope" / "task-t1-1.json"
            receipt = json.loads(receipt_path.read_text())
            assert receipt["state"] == "admitted"
            assert (receipt["run"], receipt["task"], receipt["attempt"], receipt["leaf"]) == (run, "t1", 1, leaf.name)
            assert receipt["child"]["pid"] == pid
            result = _assert_ok(_run_cmd([str(repo.binary), "reconcile", "--run", run], env=launch_env, cwd=repo.leader))
            assert json.loads(result.stdout.splitlines()[0])["desired"] == "live"
            _assert_worker_joined(proc, worker, leaf)
            assert json.loads(receipt_path.read_text()) == receipt
        finally:
            _assert_ok(_run_cmd([str(repo.binary), "abort", "--run", run], env=launch_env, cwd=repo.leader))
            proc.wait(timeout=15)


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
        with _login_scope(cmd, attempt_env, repo.path, transient=False) as (proc, _unit):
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
    with _login_scope(cmd, {**env, "AF_TEST_FAULT_LOG": str(fault_log), "AF_LITERAL": "expanded"}, repo.path, transient=False) as (proc, _unit):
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
    root = _init_delegate(seam_bin, env, repo.path)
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
    cgroup_tmp = {**env, "TMPDIR": str(root)}
    result, _unit = _run_login(_scope_exec(seam_bin, run.run_id, sys.executable, "-c", probe), cgroup_tmp, repo.path)
    observed = json.loads(_assert_ok(result).stdout.splitlines()[-1])
    assert observed["empty"] and not observed["dbus"]
    assert not Path(observed["path"]).is_relative_to("/sys/fs/cgroup")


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
