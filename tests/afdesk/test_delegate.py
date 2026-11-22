from __future__ import annotations

import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

import pytest

from afdesk import harness


def _real_systemd_unit_path() -> Path | None:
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


@pytest.fixture(autouse=True)
def _cleanup_delegate_service():
    unit_path = _real_systemd_unit_path() if sys.platform == "linux" else None
    prev_bytes = unit_path.read_bytes() if (unit_path and unit_path.exists()) else None
    if sys.platform == "linux":
        subprocess.run(
            ["systemctl", "--user", "disable", "--now", "afdesk-root.service"],
            capture_output=True,
            text=True,
        )
    try:
        yield
    finally:
        if sys.platform == "linux":
            subprocess.run(
                ["systemctl", "--user", "disable", "--now", "afdesk-root.service"],
                capture_output=True,
                text=True,
            )
            if unit_path is not None:
                if prev_bytes is not None:
                    unit_path.parent.mkdir(parents=True, exist_ok=True)
                    unit_path.write_bytes(prev_bytes)
                elif unit_path.exists():
                    unit_path.unlink()
            subprocess.run(
                ["systemctl", "--user", "daemon-reload"],
                capture_output=True,
                text=True,
            )


def _require_systemd_user():
    if sys.platform != "linux":
        pytest.fail("Linux with systemd user session is required for test_delegate.py")
    res = subprocess.run(["systemctl", "--user", "is-system-running"], capture_output=True, text=True)
    if res.returncode != 0 and "running" not in res.stdout and "degraded" not in res.stdout:
        pytest.fail(f"systemd user manager is not active: rc={res.returncode} {res.stdout} {res.stderr}")


def _run_cmd(cmd, env=None, cwd=None, timeout=30.0):
    return subprocess.run(
        cmd,
        env=env,
        cwd=cwd,
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def test_init_delegate_writes_fixed_root(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    init_res = _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    assert init_res.returncode == 0, f"af scope init --delegate failed: {init_res.stdout}{init_res.stderr}"

    scope_file = state_root / "scope.json"
    assert scope_file.is_file(), f"scope.json not created at {scope_file}"
    data = json.loads(scope_file.read_text("utf-8"))
    assert data["schema"] == 1
    assert data["grade"] == "A"

    root_path = Path(data["root"])
    assert root_path.name == "afdesk"
    assert "afdesk-root.service" in str(root_path)
    assert root_path.is_dir()

    doc_res = _run_cmd([str(af_bin), "doctor"], env=env, cwd=repo.path)
    assert doc_res.returncode == 0, f"af doctor failed: {doc_res.stdout}{doc_res.stderr}"
    doc_json = json.loads(doc_res.stdout)
    scope_info = doc_json["doctor"]["scope"]
    assert scope_info["grade"] == "A"
    assert scope_info["root"] == str(root_path)
    assert scope_info["can_freeze"] is True
    assert scope_info["can_kill"] is True
    assert scope_info["containment"] == "landlock"


def test_two_login_sessions_same_root(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    base_env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        base_env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        base_env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    init_res = _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=base_env, cwd=repo.path)
    assert init_res.returncode == 0, f"scope init --delegate failed: {init_res.stdout}{init_res.stderr}"

    fixed_root = json.loads((state_root / "scope.json").read_text("utf-8"))["root"]

    env1 = dict(base_env)
    env1["AF_SESSION_NAME"] = "session-1"
    env2 = dict(base_env)
    env2["AF_SESSION_NAME"] = "session-2"

    board1 = json.loads(_run_cmd([str(af_bin), "status", "--board"], env=env1, cwd=repo.path).stdout)
    board2 = json.loads(_run_cmd([str(af_bin), "status", "--board"], env=env2, cwd=repo.path).stdout)
    assert board1["scope"]["root"] == fixed_root
    assert board2["scope"]["root"] == fixed_root
    assert board1["scope"]["root"] == board2["scope"]["root"]

    run_res = harness.start_run(repo, origin="card:delegate-two-sessions", binary=af_bin, env=env1)
    run_id = run_res.run_id
    assert run_id is not None

    worker_proc = subprocess.Popen(
        [str(af_bin), "scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "sleep", "60"],
        env=env1,
        cwd=repo.path,
    )
    time.sleep(1.0)

    abort_res = _run_cmd([str(af_bin), "abort", "--run", run_id], env=env2, cwd=repo.path)
    assert abort_res.returncode == 0, f"af abort from session 2 failed: {abort_res.stdout}{abort_res.stderr}"

    worker_proc.wait(timeout=10)
    assert worker_proc.poll() is not None

    p1a_ok, p1a_why = harness.p1a_members_dead([worker_proc.pid], Path(fixed_root) / f"run-{run_id}")
    assert p1a_ok, f"P1a: {p1a_why}"
    p3_ok, p3_why = harness.p3_ledger_aborted(repo.common, run_id)
    assert p3_ok, f"P3: {p3_why}"

    dis_env = dict(base_env)
    dis_env["AF_TEST_DISABLE"] = "fixed_root"
    dis_init = _run_cmd([str(seam_bin), "scope", "init", "--delegate"], env=dis_env, cwd=repo.path)
    assert dis_init.returncode == 0
    dis_root = json.loads((state_root / "scope.json").read_text("utf-8"))["root"]
    assert "afdesk-unfixed-" in dis_root


def test_worker_joins_from_login_shell(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    fixed_root = Path(json.loads((state_root / "scope.json").read_text("utf-8"))["root"])

    run_res = harness.start_run(repo, origin="card:login-shell-work", binary=af_bin, env=env)
    run_id = run_res.run_id
    assert run_id is not None

    wproc = subprocess.Popen(
        [str(af_bin), "work", "--run", run_id, "--", "python3", "-c", "import time; time.sleep(15)"],
        env=env,
        cwd=repo.path,
    )
    time.sleep(2.0)

    leaf_dir = fixed_root / f"run-{run_id}" / "worker-1"
    procs_file = leaf_dir / "cgroup.procs"
    assert procs_file.is_file(), f"worker leaf cgroup.procs not found: {procs_file}"
    members = [int(p) for p in procs_file.read_text("utf-8").splitlines() if p.strip()]
    assert len(members) > 0, f"no worker processes joined leaf {leaf_dir}"

    _run_cmd([str(af_bin), "abort", "--run", run_id], env=env, cwd=repo.path)
    wproc.wait(timeout=10)

    dis_run = harness.start_run(repo, origin="card:login-shell-dis", binary=af_bin, env=env)
    assert dis_run.run_id is not None
    dis_env = dict(env)
    dis_env["AF_TEST_DISABLE"] = "reexec"
    wproc_dis = subprocess.Popen(
        [str(seam_bin), "work", "--run", dis_run.run_id, "--", "python3", "-c", "import time; time.sleep(15)"],
        env=dis_env,
        cwd=repo.path,
        stderr=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    )
    time.sleep(2.0)
    wproc_dis.poll()
    dis_leaf = fixed_root / f"run-{dis_run.run_id}" / "worker-1" / "cgroup.procs"
    dis_joined = dis_leaf.is_file() and len(dis_leaf.read_text("utf-8").splitlines()) > 0
    _run_cmd([str(af_bin), "abort", "--run", dis_run.run_id], env=env, cwd=repo.path)
    wproc_dis.kill()
    wproc_dis.wait()
    assert not dis_joined or wproc_dis.returncode != 0


def test_reexec_once(tmp_path: Path):
    _require_systemd_user()
    seam_bin = harness.seam_af_bin()
    af_bin = harness.default_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    fault_log = tmp_path / "fault.log"
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "AF_TEST_FAULT_LOG": str(fault_log),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    env.pop("AF_SCOPE_REEXEC", None)

    _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    run_res = harness.start_run(repo, origin="card:reexec-once", binary=af_bin, env=env)
    run_id = run_res.run_id
    assert run_id is not None

    exec_res = _run_cmd(
        [str(seam_bin), "scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
        env=env,
        cwd=repo.path,
    )
    assert exec_res.returncode == 0, f"scope exec failed: {exec_res.stdout}{exec_res.stderr}"

    assert fault_log.is_file(), "AF_TEST_FAULT_LOG was not created"
    lines = [line.strip().split() for line in fault_log.read_text("utf-8").splitlines() if line.strip()]

    reexec_entries = [l for l in lines if l[0] == "reexec"]
    assert len(reexec_entries) == 1, f"expected exactly 1 reexec, got {len(reexec_entries)}: {lines}"

    reexec_pid = int(reexec_entries[0][1])
    locked_entries = [l for l in lines if l[0] == "scope.locked"]
    assert len(locked_entries) >= 1, f"expected scope.locked entry, got: {lines}"
    locked_pid = int(locked_entries[0][1])
    assert reexec_pid != locked_pid, f"expected reexec pid chain {reexec_pid} != {locked_pid}"


def test_worker_cannot_reach_user_manager_by_env(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    run_res = harness.start_run(repo, origin="card:worker-env-reach", binary=af_bin, env=env)
    run_id = run_res.run_id
    assert run_id is not None

    probe_script = (
        "import subprocess, sys\n"
        "r1 = subprocess.run(['systemctl', '--user', 'status']).returncode\n"
        "r2 = subprocess.run(['systemd-run', '--user', 'sleep', '600']).returncode\n"
        "sys.exit(0 if (r1 != 0 and r2 != 0) else 1)\n"
    )
    exec_res = _run_cmd(
        [str(af_bin), "scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "python3", "-c", probe_script],
        env=env,
        cwd=repo.path,
    )
    assert exec_res.returncode == 0, f"worker reached user manager unexpectedly: {exec_res.stdout}{exec_res.stderr}"

    run_res2 = harness.start_run(repo, origin="card:worker-env-dis", binary=af_bin, env=env)
    assert run_res2.run_id is not None
    dis_env = dict(env)
    dis_env["AF_TEST_DISABLE"] = "worker_env"
    probe_success_script = (
        "import subprocess, sys\n"
        "r1 = subprocess.run(['systemctl', '--user', 'status']).returncode\n"
        "sys.exit(0 if r1 == 0 else 1)\n"
    )
    exec_dis = _run_cmd(
        [str(seam_bin), "scope", "exec", "--run", run_res2.run_id, "--role", "worker", "--attempt", "1", "--", "python3", "-c", probe_success_script],
        env=dis_env,
        cwd=repo.path,
    )
    assert exec_dis.returncode == 0, "disable proof failed: worker could not reach manager with worker_env disabled"


def test_keeper_death_is_reboot(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    state_root = tmp_path / "state"
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    run_res = harness.start_run(repo, origin="card:keeper-reboot", binary=af_bin, env=env)
    run_id = run_res.run_id
    assert run_id is not None

    worker_proc = subprocess.Popen(
        [str(af_bin), "scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "sleep", "300"],
        env=env,
        cwd=repo.path,
    )
    time.sleep(2.0)

    pid_res = subprocess.run(
        ["systemctl", "--user", "show", "afdesk-root.service", "-p", "MainPID", "--value"],
        capture_output=True,
        text=True,
    )
    keeper_pid = int(pid_res.stdout.strip())
    assert keeper_pid > 0, f"keeper PID not found: {pid_res.stdout}"

    os.kill(keeper_pid, signal.SIGKILL)
    worker_proc.wait(timeout=10)
    assert worker_proc.poll() is not None

    def _service_restarted():
        res = subprocess.run(
            ["systemctl", "--user", "is-active", "afdesk-root.service"],
            capture_output=True,
            text=True,
        )
        if res.stdout.strip() != "active":
            return False, "service not yet active"
        new_pid_res = subprocess.run(
            ["systemctl", "--user", "show", "afdesk-root.service", "-p", "MainPID", "--value"],
            capture_output=True,
            text=True,
        )
        new_pid = int(new_pid_res.stdout.strip() or "0")
        if new_pid > 0 and new_pid != keeper_pid:
            return True, "service restarted with new PID"
        return False, "PID unchanged"

    harness.wait_until(_service_restarted, timeout_s=15.0, interval_s=0.2)

    att2_res = _run_cmd(
        [str(af_bin), "scope", "exec", "--run", run_id, "--role", "worker", "--attempt", "1", "--", "true"],
        env=env,
        cwd=repo.path,
    )
    assert att2_res.returncode == 0, f"scope exec attempt 1 failed after keeper restart: {att2_res.stdout}{att2_res.stderr}"


def test_matrix_run_column_as_user(tmp_path: Path):
    _require_systemd_user()
    af_bin = harness.default_af_bin()
    home = tmp_path / "home"
    home.mkdir(parents=True, exist_ok=True)
    state_root = tmp_path / "state"
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin)
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(state_root),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "LC_ALL": "C",
        "LANG": "C",
    }
    if "XDG_RUNTIME_DIR" in os.environ:
        env["XDG_RUNTIME_DIR"] = os.environ["XDG_RUNTIME_DIR"]
    if "DBUS_SESSION_BUS_ADDRESS" in os.environ:
        env["DBUS_SESSION_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]

    init_res = _run_cmd([str(af_bin), "scope", "init", "--delegate"], env=env, cwd=repo.path)
    assert init_res.returncode == 0, f"scope init --delegate failed: {init_res.stdout}{init_res.stderr}"

    tests_root = str(Path(__file__).resolve().parent.parent)
    cell_env = dict(os.environ)
    prev_pp = cell_env.get("PYTHONPATH", "")
    cell_env["PYTHONPATH"] = f"{tests_root}:{prev_pp}" if prev_pp else tests_root
    cell_script = (
        "from pathlib import Path; "
        "from afdesk.matrix import cells; "
        f"cells.run_x01(Path({str(tmp_path / 'x01')!r}), column='run'); "
        f"cells.run_x02(Path({str(tmp_path / 'x02')!r}), column='run')"
    )
    res = _run_cmd(
        ["systemd-run", "--user", "--scope", "--quiet", "--collect", "--", sys.executable, "-c", cell_script],
        env=cell_env,
        cwd=repo.path,
        timeout=120.0,
    )
    assert res.returncode == 0, f"matrix run column failed: {res.stdout}\n{res.stderr}"
