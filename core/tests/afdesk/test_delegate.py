from __future__ import annotations

from contextlib import contextmanager
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import uuid

import pytest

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

    try:
        decoded = re.sub(rb"\\(x[0-9a-fA-F]{2}|[0-3][0-7]{2}|.)", unescape, value)
    except (KeyError, ValueError):
        return None
    return Path(os.fsdecode(decoded)) if decoded.startswith(b"/") and b"\0" not in decoded else None


def _real_systemd_unit_path() -> Path:
    res = subprocess.run(
        ["systemctl", "--user", "show-environment"],
        capture_output=True,
        timeout=30,
        check=True,
    )
    values = dict(line.split(b"=", 1) for line in res.stdout.split(b"\n") if b"=" in line)
    xdg = _systemd_environment_path(values.get(b"XDG_CONFIG_HOME", b""))
    home = _systemd_environment_path(values.get(b"HOME", b""))
    cfg = xdg or (home / ".config" if home is not None else None)
    assert cfg is not None, "systemd user manager has no absolute config directory"
    return cfg / "systemd" / "user" / UNIT


def _systemctl(*args: str):
    return _run_cmd(["systemctl", "--user", *args])


def _unit_value(property_name: str) -> str:
    return _systemctl("show", UNIT, "-p", property_name, "--value").stdout.strip()


def _unit_state() -> tuple[str, str]:
    enabled = _systemctl("is-enabled", UNIT)
    active = _systemctl("is-active", UNIT)
    assert enabled.returncode in {0, 1, 4}, enabled
    assert active.returncode in {0, 3, 4} and active.stdout.strip(), active
    return enabled.stdout.strip(), active.stdout.strip()


def _unit_identity() -> tuple[str, int]:
    properties = _assert_ok(_systemctl("show", UNIT, "-p", "InvocationID", "-p", "MainPID"))
    values = dict(line.split("=", 1) for line in properties.stdout.splitlines())
    return values["InvocationID"], int(values["MainPID"])


class DelegateService:
    def __init__(self, unit_path: Path):
        self.unit_path = unit_path
        self.marker = f"afdesk-k16-{uuid.uuid4().hex}"
        self.executables: dict[Path, tuple[int, int]] = {}
        self.invocation: str | None = None
        self.group: str | None = None

    def executable(self, binary: Path, directory: Path) -> Path:
        target = directory / self.marker / binary.name
        target.parent.mkdir()
        shutil.copy2(binary, target)
        target = target.resolve(strict=True)
        st = target.stat()
        self.executables[target] = (st.st_dev, st.st_ino)
        return target

    @contextmanager
    def owned_keeper(self):
        invocation, pid = _unit_identity()
        if pid <= 0:
            raise ProcessLookupError(f"{UNIT} has no MainPID")
        assert len(invocation) == 32 and int(invocation, 16)
        pidfd = os.pidfd_open(pid)
        try:
            exe = Path(f"/proc/{pid}/exe")
            st = exe.stat()
            exe_path = exe.resolve(strict=True)
            assert self.executables.get(exe_path) == (st.st_dev, st.st_ino), (
                f"refusing unowned {UNIT} invocation {invocation}"
            )
            assert Path(_unit_value("FragmentPath")) == self.unit_path
            group = _unit_value("ControlGroup")
            assert group.startswith("/") and group.endswith(f"/{UNIT}")
            assert self.group in (None, group)
            assert _pid_group(pid) in (group, f"{group}/keeper")
            if _unit_identity() != (invocation, pid):
                raise ProcessLookupError(f"{UNIT} changed while its identity was checked")
            yield invocation, pid, pidfd, group
        finally:
            os.close(pidfd)

    def claim(self, *, restarted_from: str | None = None) -> tuple[str, int]:
        with self.owned_keeper() as (invocation, pid, _, group):
            if restarted_from is not None:
                assert self.invocation == restarted_from and invocation != restarted_from
            else:
                assert self.invocation in (None, invocation)
            self.invocation, self.group = invocation, group
            return invocation, pid

    @contextmanager
    def keeper(self):
        with self.owned_keeper() as (invocation, pid, pidfd, group):
            assert self.invocation == invocation and self.group == group
            yield invocation, pid, pidfd

    def stop(self):
        signalled = None

        def stopped():
            nonlocal signalled
            state = _unit_state()[1]
            if state in {"inactive", "unknown"}:
                return True, f"{UNIT} is {state}"
            try:
                with self.owned_keeper() as (invocation, _, pidfd, _):
                    if signalled != invocation:
                        signal.pidfd_send_signal(pidfd, signal.SIGTERM)
                        signalled = invocation
            except (FileNotFoundError, ProcessLookupError, AssertionError) as err:
                return False, f"{UNIT} is {state}: {err}"
            return False, f"{UNIT} is {state}"

        harness.wait_until(stopped, timeout_s=10, interval_s=0.1)


@pytest.fixture
def delegate_service():
    with delegate_service_restored() as service:
        yield service


@contextmanager
def delegate_service_restored():
    _require_systemd_user()
    unit_path = _real_systemd_unit_path()
    enabled, active = _unit_state()
    assert active in {"inactive", "unknown"}, (
        f"K16 requires a user manager without a running {UNIT}: {enabled}, {active}"
    )
    service = DelegateService(unit_path)
    unit_path.parent.mkdir(parents=True, exist_ok=True)
    wants = unit_path.parent / "default.target.wants" / UNIT
    drop_in = unit_path.with_name(f"{UNIT}.d") / f"{service.marker}.conf"
    had_wants_dir = wants.parent.is_dir()
    had_drop_in_dir = drop_in.parent.is_dir()
    backup_dir = Path(tempfile.mkdtemp(prefix=".afdesk-test-backup-", dir=unit_path.parent))
    (backup_dir / "state.json").write_text(json.dumps({"enabled": enabled, "active": active}))
    saved = {}
    added_drop_in = False
    try:
        for path in (unit_path, wants):
            backup = backup_dir / ("wants" if path == wants else UNIT)
            if os.path.lexists(path):
                path.rename(backup)
                saved[path] = backup
            else:
                saved[path] = None
        drop_in.parent.mkdir(exist_ok=True)
        with drop_in.open("x") as stream:
            added_drop_in = True
            stream.write("[Service]\nRestartPreventExitStatus=SIGTERM\n")
        yield service
    finally:
        try:
            if os.path.lexists(unit_path) and unit_path in saved:
                assert not unit_path.is_symlink() and service.marker in unit_path.read_text()
            if os.path.lexists(wants) and wants in saved:
                assert wants.is_symlink() and wants.resolve() == unit_path
            service.stop()
            if added_drop_in:
                drop_in.unlink()
            if not had_drop_in_dir and drop_in.parent.is_dir() and not any(drop_in.parent.iterdir()):
                drop_in.parent.rmdir()
            for path, backup in saved.items():
                if backup is not None:
                    backup.replace(path)
                else:
                    path.unlink(missing_ok=True)
            if not had_wants_dir and wants.parent.is_dir() and not any(wants.parent.iterdir()):
                wants.parent.rmdir()
            _assert_ok(_systemctl("daemon-reload"))
            assert _unit_state() == (enabled, active)
        except Exception as err:
            raise RuntimeError(f"{UNIT} restoration failed. Backup: {backup_dir}") from err
        shutil.rmtree(backup_dir)


def _require_systemd_user():
    if sys.platform != "linux":
        pytest.fail("Linux with systemd user session is required for test_delegate.py")
    res = _systemctl("is-system-running")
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


def _init_delegate(service: DelegateService, af_bin: Path, env: dict, cwd: Path, directory: Path) -> Path:
    keeper_bin = service.executable(af_bin, directory)
    result = _assert_ok(_run_cmd([str(keeper_bin), "scope", "init", "--delegate"], env=env, cwd=cwd))
    service.claim()
    return Path(json.loads(result.stdout)["root"])


def _systemd_literal_option() -> list[str]:
    version = _assert_ok(_run_cmd(["systemd-run", "--version"])).stdout.split()[1]
    return ["--expand-environment=no"] if int(version) >= 254 else []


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
    return _running_command(cmd, launch_env, cwd, unit)


@contextmanager
def _running_command(cmd, env, cwd, unit=None):
    proc = subprocess.Popen(cmd, env=env, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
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


@contextmanager
def _manual_delegated_root():
    unit = f"afdesk-k16-manual-{uuid.uuid4().hex}.service"
    _assert_ok(_run_cmd([
        "sudo", "-n", "systemd-run", "--system", "--quiet", "--collect", f"--unit={unit}",
        "--property=Type=exec", "--property=RuntimeMaxSec=2min", "--property=Delegate=yes",
        f"--property=User={os.getuid()}", "--", "/bin/sleep", "120",
    ]))
    try:
        group = _assert_ok(_run_cmd(["systemctl", "show", unit, "-p", "ControlGroup", "--value"])).stdout.strip()
        assert group.startswith("/") and Path(group).name == unit
        yield Path("/sys/fs/cgroup") / group.lstrip("/")
    finally:
        _assert_ok(_run_cmd(["sudo", "-n", "systemctl", "stop", unit]))


@contextmanager
def _isolated_login_server(tmp_path: Path):
    sshd = Path(shutil.which("sshd") or "/usr/sbin/sshd")
    assert os.access(sshd, os.X_OK), "OpenSSH sshd is required for isolated PAM login tests"
    account = pwd.getpwuid(os.getuid())
    key_dir = tmp_path / "isolated-ssh"
    key_dir.mkdir(mode=0o700)
    host = key_dir / "host_ed25519"
    client = key_dir / "client_ed25519"
    for key in (host, client):
        _assert_ok(_run_cmd(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key)]))

    with socket.socket() as reservation:
        reservation.bind(("127.0.0.1", 0))
        port = reservation.getsockname()[1]
    runtime = f"afdesk-k16-login-{uuid.uuid4().hex}"
    unit = f"{runtime}.service"
    config = key_dir / "sshd.conf"
    config.write_text(
        f"Port {port}\nListenAddress 127.0.0.1\nHostKey {json.dumps(str(host))}\n"
        f"AuthorizedKeysFile {json.dumps(str(client.with_suffix('.pub')))}\n"
        f"PidFile /run/{runtime}/sshd.pid\nAllowUsers {account.pw_name}\n"
        "UsePAM yes\nStrictModes no\nAuthenticationMethods publickey\n"
        "PasswordAuthentication no\nKbdInteractiveAuthentication no\n"
        "PubkeyAuthentication yes\nPermitRootLogin no\nPermitUserRC no\nUseDNS no\n",
        encoding="utf-8",
    )
    hosts = key_dir / "known_hosts"
    public = host.with_suffix(".pub").read_text(encoding="utf-8").strip()
    hosts.write_text(f"[127.0.0.1]:{port} {public}\n", encoding="utf-8")
    user_ssh = json.dumps(f"-{Path(account.pw_dir) / '.ssh'}")
    try:
        _assert_ok(_run_cmd([
            "sudo", "-n", "systemd-run", "--system", "--quiet", "--collect", f"--unit={unit}",
            "--property=Type=exec", "--property=RuntimeMaxSec=5min",
            f"--property=RuntimeDirectory={runtime}", "--property=RuntimeDirectoryMode=0700",
            f"--property=InaccessiblePaths=-/etc/ssh {user_ssh}", *_systemd_literal_option(), "--",
            "/bin/sh", "-c", '"$1" -t -f "$2" && exec "$1" -D -e -f "$2"',
            "sh", str(sshd), str(config),
        ]))

        def listening():
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                    return True, ""
            except OSError as error:
                return False, str(error)

        harness.wait_until(listening, timeout_s=5.0, interval_s=0.05)
        yield [
            "ssh", "-F", "/dev/null", "-T", "-p", str(port), "-o", f'IdentityFile="{client}"',
            "-o", "IdentityAgent=none", "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=5", "-o", "ControlMaster=no", "-o", "ControlPath=none",
            "-o", "StrictHostKeyChecking=yes", "-o", "GlobalKnownHostsFile=/dev/null",
            "-o", "UpdateHostKeys=no", "-o", "HostKeyAlgorithms=ssh-ed25519",
            "-o", f'UserKnownHostsFile="{hosts}"', f"{account.pw_name}@127.0.0.1",
        ]
    finally:
        stopped = _run_cmd(["sudo", "-n", "systemctl", "stop", unit])
        assert stopped.returncode == 0 or (
            stopped.returncode == 5 and "not loaded" in stopped.stderr.lower()
        ), stopped
        shutil.rmtree(key_dir)


def _pam_login(ssh_command: list[str], argv: list[str], env: dict, cwd: Path):
    launch_env = shlex.join(["/usr/bin/env", "-i", *(f"{key}={value}" for key, value in env.items())])
    remote = f'{launch_env} XDG_SESSION_ID="$XDG_SESSION_ID" {shlex.join(argv)}'
    command = [*ssh_command, f"cd {shlex.quote(str(cwd))} && exec {remote}"]
    return _running_command(command, None, cwd)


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


def test_init_delegate_writes_fixed_root(tmp_path: Path, delegate_service: DelegateService):
    af_bin = harness.default_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    spaced_bin = tmp_path / 'af path %i "quoted" ${HOME}'
    shutil.copy2(af_bin, spaced_bin)
    root_path = _init_delegate(delegate_service, spaced_bin, env, repo.path, tmp_path)

    data = json.loads((state_root / "scope.json").read_text("utf-8"))
    assert data["schema"] == 1
    assert data["grade"] == "A"
    assert data["delegated"] is True
    group = _unit_value("ControlGroup")
    keeper = int(_unit_value("MainPID"))
    assert root_path == Path("/sys/fs/cgroup") / group.lstrip("/") / "afdesk"
    assert _pid_group(keeper) == f"{group}/keeper"
    assert Path(f"/proc/{keeper}/exe").resolve(strict=True) == tmp_path / delegate_service.marker / spaced_bin.name
    assert _unit_value("KillMode") == "control-group"

    stale = root_path / ".afdesk-init-probe-4294967295-1-0"
    stale.mkdir()
    try:
        doc_res = _run_cmd([str(af_bin), "doctor"], env=env, cwd=repo.path)
        assert stale.is_dir(), "doctor removed a cgroup"
    finally:
        if stale.is_dir():
            stale.rmdir()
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

    manual_state = tmp_path / "manual-state"
    manual_env = {**env, "AGENT_FLOW_STATE_ROOT": str(manual_state)}
    with _manual_delegated_root() as manual_root:
        assert all((manual_root / name).stat().st_uid == 0 for name in ("cgroup.kill", "cgroup.freeze"))
        _assert_ok(_run_cmd([str(af_bin), "scope", "init", "--root", str(manual_root)], env=manual_env, cwd=repo.path))
        manual = _run_cmd([str(af_bin), "doctor"], env=manual_env, cwd=repo.path)
        manual_info = json.loads(manual.stdout)["doctor"]["scope"]
        assert manual_info == {**scope_info, "root": str(manual_root)}


def _cross_session_run(service: DelegateService, tmp_path: Path, af_bin: Path, ssh_command: list[str], *, disable: bool):
    state_root, home, env = _delegate_env(tmp_path)
    if disable:
        env["AF_TEST_DISABLE"] = "fixed_root"
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    init = [str(service.executable(af_bin, tmp_path)), "scope", "init", "--delegate"]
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
        "data = dict(pid=os.getpid(), session=os.environ['XDG_SESSION_ID'], group=pathlib.Path('/proc/self/cgroup').read_text(), root=config['root'], board=board, started=started)\n"
        f"pathlib.Path({str(report)!r}).write_text(json.dumps(data))\n"
        f"argv = {[str(af_bin), 'work', '--run']!r} + [run] + {['--', sys.executable, str(FAKE_WORKER), '--report', str(worker_report), '--setsid-children', '2', '--hold-index-lock', '--exit-after', '90']!r}\n"
        "os.execv(argv[0], argv)\n"
    )
    with _pam_login(ssh_command, [sys.executable, "-c", first_script], env, repo.path) as (proc, _):
        try:
            first = scenario.wait_report(report)
        except AssertionError:
            if proc.poll() is not None:
                stdout, stderr = proc.communicate()
                raise AssertionError(f"ssh localhost login failed: {proc.returncode} {stdout}{stderr}")
            raise
        service.claim()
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
                "import json, os, pathlib, subprocess\n"
                f"config = json.loads(subprocess.check_output({init!r}, text=True))\n"
                f"board = json.loads(subprocess.check_output({board_args!r}, text=True))\n"
                f"ledger = pathlib.Path({str(repo.common / 'agent-flow/control.jsonl')!r})\n"
                "frame = ledger.read_bytes()\n"
                f"replayed = [json.loads(line) for line in subprocess.check_output({start!r}, text=True).splitlines() if line.strip().startswith('{{')][-1]\n"
                f"assert replayed['run'] == {run_id!r} and replayed['idempotent'] is True, replayed\n"
                "assert ledger.read_bytes() == frame\n"
                "events = [json.loads(line) for line in frame.splitlines()]\n"
                f"[request] = [row for row in events if row['type'] == 'start.requested' and row['payload']['request_id'] == {request!r}]\n"
                "assert set(request) == {'seq', 'ts', 'type', 'prev_hash', 'hash', 'payload'}\n"
                "assert set(request['payload']) == {'request_id', 'origin', 'run', 'by', 'scope_root', 'start_args'}\n"
                f"genesis = (ledger.parent / 'runs' / {run_id!r} / 'ledger.jsonl').read_bytes().splitlines()\n"
                "assert sum(json.loads(row)['type'] == 'run.created' for row in genesis) == 1\n"
                f"abort = subprocess.run({abort_args!r}, capture_output=True, text=True)\n"
                "data = dict(session=os.environ['XDG_SESSION_ID'], group=pathlib.Path('/proc/self/cgroup').read_text(), board=board, "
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
            with _pam_login(ssh_command, [sys.executable, "-c", second_script], env, repo.path) as (second_proc, _):
                stdout, stderr = second_proc.communicate(timeout=45)
                assert second_proc.returncode == 0, f"ssh localhost login failed: {stdout}{stderr}"
            second = json.loads(stdout)
            first_group, second_group = [
                Path(data["group"].strip().removeprefix("0::")) for data in (first, second)
            ]
            user_slice = Path(f"/user.slice/user-{os.getuid()}.slice")
            for data, group in zip((first, second), (first_group, second_group)):
                assert data["session"] and group == user_slice / f"session-{data['session']}.scope", data
            assert first["session"] != second["session"]
            assert first_group != second_group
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


def test_two_login_sessions_same_root(tmp_path: Path, delegate_service: DelegateService):
    assert os.getuid() != 0, "K16 sessions must run as a regular user"
    with _isolated_login_server(tmp_path) as ssh_command:
        _cross_session_run(delegate_service, tmp_path / "fixed", harness.default_af_bin(), ssh_command, disable=False)
        with pytest.raises(AssertionError, match="different roots across login sessions"):
            _cross_session_run(delegate_service, tmp_path / "unfixed", harness.seam_af_bin(), ssh_command, disable=True)


def test_worker_joins_from_login_shell(tmp_path: Path, delegate_service: DelegateService):
    af_bin = harness.default_af_bin()
    seam_bin = harness.seam_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    root = _init_delegate(delegate_service, af_bin, env, repo.path, tmp_path)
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


def test_reexec_once(tmp_path: Path, delegate_service: DelegateService):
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

    root = _init_delegate(delegate_service, af_bin, env, repo.path, tmp_path)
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
    fake_dir = tmp_path / "caller-path"
    fake_dir.mkdir()
    marker = tmp_path / "path-called"
    fake = fake_dir / "systemd-run"
    fake.write_text(f"#!/bin/sh\ntouch {shlex.quote(str(marker))}\nexit 92\n")
    fake.chmod(0o755)
    login_env = {
        **env, "PATH": f"{fake_dir}:{env['PATH']}",
        "AF_TEST_FAULT_LOG": str(fault_log), "AF_LITERAL": "expanded",
    }
    with _login_scope(cmd, login_env, repo.path, transient=False) as (proc, _unit):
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
            assert not marker.exists()
        finally:
            _assert_ok(_run_cmd([str(af_bin), "abort", "--run", run.run_id], env=env, cwd=repo.path))
            proc.wait(timeout=10)


def test_worker_cannot_reach_user_manager_by_env(tmp_path: Path, delegate_service: DelegateService):
    seam_bin = harness.seam_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=seam_bin, state_root=state_root, home=home)
    root = _init_delegate(delegate_service, seam_bin, env, repo.path, tmp_path)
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


def test_keeper_death_is_reboot(tmp_path: Path, delegate_service: DelegateService):
    af_bin = harness.default_af_bin()
    state_root, home, env = _delegate_env(tmp_path)
    repo = harness.new_repo(tmp_path / "repo", binary=af_bin, state_root=state_root, home=home)
    root = _init_delegate(delegate_service, af_bin, env, repo.path, tmp_path)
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
        restarts = int(_unit_value("NRestarts"))
        with delegate_service.keeper() as (invocation, keeper, pidfd):
            assert _pid_group(keeper) == f"{group}/keeper"
            signal.pidfd_send_signal(pidfd, signal.SIGKILL)
        harness.wait_until(lambda: harness.p1a_members_dead(worker["all_pids"], scope), timeout_s=15)
        proc.wait(timeout=15)

    def restarted():
        new_invocation, new_pid = _unit_identity()
        if new_invocation == invocation or new_pid in (0, keeper) or not root.is_dir():
            return False, f"keeper PID={new_pid}, root exists={root.is_dir()}"
        try:
            ready = (_pid_group(new_pid) == f"{group}/keeper" and not leaf.exists()
                     and int(_unit_value("NRestarts")) > restarts)
        except (FileNotFoundError, ProcessLookupError):
            ready = False
        return ready, f"keeper PID={new_pid}, ready={ready}"

    harness.wait_until(restarted, timeout_s=15, interval_s=0.2)
    delegate_service.claim(restarted_from=invocation)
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


def test_keeper_restart_before_claim_still_restores_unit(tmp_path: Path):
    _require_systemd_user()
    prior_state = _unit_state()
    _, _, env = _delegate_env(tmp_path)
    with pytest.raises(AssertionError, match="injected before claim"):
        with delegate_service_restored() as service:
            root = _init_delegate(service, harness.default_af_bin(), env, tmp_path, tmp_path)
            with service.keeper() as (previous, keeper, pidfd):
                signal.pidfd_send_signal(pidfd, signal.SIGKILL)

            def restarted():
                current, pid = _unit_identity()
                return current != previous and pid not in (0, keeper) and root.is_dir(), (
                    f"{UNIT}: {current} PID={pid}"
                )

            harness.wait_until(restarted, timeout_s=15, interval_s=0.2)
            assert service.invocation == previous
            raise AssertionError("injected before claim")
    assert _unit_state() == prior_state


def test_continue_requires_keeper_only_when_it_has_control_work(
    tmp_path: Path, delegate_service: DelegateService, monkeypatch,
):
    af_bin = harness.default_af_bin()
    _, _, env = _delegate_env(tmp_path)
    root = _init_delegate(delegate_service, af_bin, env, tmp_path, tmp_path)
    (owned_bin,) = delegate_service.executables
    seams_dir = tmp_path / "seams"
    seams_dir.mkdir()
    seam = delegate_service.executable(harness.seam_af_bin(), seams_dir)
    for key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"):
        if key in env:
            monkeypatch.setenv(key, env[key])
    monkeypatch.setenv("AF_BIN", str(owned_bin))
    monkeypatch.setenv("AF_SEAM_BIN", str(seam))
    monkeypatch.setenv("AF_MATRIX_DELEGATED_ROOT", str(root))

    with (
        scenario.open_cell(tmp_path / "waiting", done_capable=True) as waiting_cell,
        scenario.open_cell(tmp_path / "verifying", done_capable=True) as cell,
    ):
        request = str(uuid.uuid4())
        waiting = waiting_cell.start_run(origin="card:k16-human", request_id=request)
        verifying = cell.start_run(origin="card:k16-verifying")
        assert waiting.run_id and waiting.ws_path and verifying.run_id and verifying.ws_path
        scenario.prepare_work_handoff(cell, verifying.run_id, verifying.ws_path)
        command = ["continue", "--run", waiting.run_id]
        (waiting_cell.repo.path / "README.md").write_text("changed by the user\n", encoding="utf-8")
        fault_log = tmp_path / "continue.faults"
        fault_log.touch()
        attempt_env = {"AF_TEST_FAULT_LOG": str(fault_log)}
        with _login_scope(
            [str(waiting_cell.seam_bin), *command], waiting_cell.env(attempt_env),
            waiting.ws_path, transient=False,
        ) as (proc, _):
            stdout, stderr = proc.communicate(timeout=15)
            baseline = subprocess.CompletedProcess(proc.args, proc.returncode, stdout, stderr)
        assert baseline.returncode == 2, baseline
        before = harness.parse_report(baseline)
        assert before["decision"] == {"decision": "blocked", "reason": "leader_status_drift"}, before

        assert "reexec " not in fault_log.read_text()

        def start_args(fixture, request_id, origin):
            return [
                "start", "--spec", str(fixture.spec_file), "--composition",
                harness.DEFAULT_COMPOSITION, "--profile", "fixture", "--request-id",
                request_id, "--origin", origin,
            ]

        committed = start_args(waiting_cell, request, "card:k16-human")
        cancelled_id = str(uuid.uuid4())
        cancelled = start_args(cell, cancelled_id, "card:k16-cancelled")
        pending = cell.run_af(cancelled, env={"AF_TEST_FAULT": "start.requested:fail"}, timeout=15)
        assert pending.returncode != 0 and "injected fault: start.requested" in pending.stderr, pending
        _assert_ok(cell.run_af(["abort", "--request", cancelled_id], timeout=15))

        ledger = waiting_cell.repo.common / "agent-flow" / "control.jsonl"
        before_bytes = ledger.read_bytes()
        [requested] = [
            row for line in before_bytes.splitlines()
            if (row := json.loads(line))["type"] == "start.requested"
        ]
        assert set(requested) == {"seq", "ts", "type", "prev_hash", "hash", "payload"}
        assert set(requested["payload"]) == {
            "request_id", "origin", "run", "by", "scope_root", "start_args",
        }
        assert requested["payload"]["scope_root"] == str(root)

        delegate_service.stop()
        harness.wait_until(lambda: (not root.exists(), f"{root} still exists"), timeout_s=10)
        replayed = _assert_ok(waiting_cell.run_af(committed, timeout=15))
        report = harness.parse_report(replayed)
        assert report["run"] == waiting.run_id and report["idempotent"] is True
        assert ledger.read_bytes() == before_bytes

        tombstone = cell.run_af(cancelled, timeout=15)
        assert tombstone.returncode == 2 and "start_cancelled" in tombstone.stderr, tombstone

        retry = waiting_cell.run_af(command, cwd=waiting.ws_path, env=attempt_env, timeout=15)
        assert retry.returncode == baseline.returncode, retry
        assert harness.parse_report(retry)["decision"] == before["decision"]
        assert "reexec " not in fault_log.read_text()

        refused = cell.run_af(
            ["continue", "--run", verifying.run_id], cwd=verifying.ws_path, timeout=15,
        )
        assert refused.returncode == 78 and "no_scope" in refused.stderr, refused
        assert not any((cell.state_root / "verify").glob(f"*/{verifying.run_id}"))

        start = ["start", "--spec", str(cell.spec_file), "--composition", harness.DEFAULT_COMPOSITION]
        for args in ([], ["--origin", "card:k16-no-keeper", "--request-id", str(uuid.uuid4())]):
            refused = cell.run_af(start + args, timeout=15)
            assert refused.returncode == 78 and "no_scope" in refused.stderr, refused


def _configure_delegate_reexec_env(
    tmp_path: Path, delegate_service: DelegateService, monkeypatch,
) -> tuple[Path, Path]:
    _, _, env = _delegate_env(tmp_path)
    root = _init_delegate(delegate_service, harness.default_af_bin(), env, tmp_path, tmp_path)
    (owned_bin,) = delegate_service.executables
    seams_dir = tmp_path / "seams"
    seams_dir.mkdir()
    seam = delegate_service.executable(harness.seam_af_bin(), seams_dir)
    for key in ("XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"):
        if key in env:
            monkeypatch.setenv(key, env[key])
    monkeypatch.setenv("AF_BIN", str(owned_bin))
    monkeypatch.setenv("AF_SEAM_BIN", str(seam))
    monkeypatch.setenv("AF_MATRIX_DELEGATED_ROOT", str(root))
    return root, seam


def _sigterm_pending_for(pid: int) -> bool:
    mask = 1 << (signal.SIGTERM - 1)
    for line in Path(f"/proc/{pid}/status").read_text(encoding="utf-8").splitlines():
        if line.startswith(("SigPnd:", "ShdPnd:")):
            if int(line.split(":", 1)[1].strip(), 16) & mask:
                return True
    return False


@pytest.mark.parametrize("partial", [False, True])
def test_continue_reexec_reports_own_appends(tmp_path: Path, delegate_service: DelegateService, monkeypatch, partial):
    root, seam = _configure_delegate_reexec_env(tmp_path, delegate_service, monkeypatch)

    files = {".agent-flow/team.yaml": "schema: 1\npolicy_envelope:\n  override_max: {provider_retry.max: 8}\n"}
    with scenario.open_cell(tmp_path / "verify", done_capable=True, extra_files=files) as cell:
        run = cell.start_run(origin="card:k16-continued")
        assert run.run_id and run.ws_path
        scenario.prepare_work_handoff(cell, run.run_id, run.ws_path)
        initial = len(harness.ledger_records(cell.repo.common, run.run_id))
        fault_log = tmp_path / "continue.faults"
        points = "verify.unlocked:hang"
        if partial:
            points += ",verify.provisioned:fail"
        faults = {"AF_TEST_FAULT": points, "AF_TEST_FAULT_LOG": str(fault_log)}
        cmd = [str(seam), "continue", "--run", run.run_id]
        with _login_scope(cmd, cell.env(faults), run.ws_path, transient=False) as (proc, _):
            hit = harness.wait_fault(fault_log, "verify.unlocked", timeout=30)
            pidfd = os.pidfd_open(hit.pid)
            try:
                stat = Path(f"/proc/{hit.pid}/stat")
                assert int(stat.read_text().rsplit(")", 1)[1].split()[1]) == proc.pid
                control = root / f"run-{run.run_id}" / f"control-{hit.pid}"
                assert _pid_group(hit.pid) == "/" + str(control.relative_to("/sys/fs/cgroup"))

                def stopped():
                    state = stat.read_text().rsplit(")", 1)[1].split()[0]
                    return state in {"T", "t"}, f"process state: {state}"

                harness.wait_until(stopped, timeout_s=5)
                try:
                    mid = harness.ledger_records(cell.repo.common, run.run_id)[initial:]
                    assert any(row["type"] == "evidence.tree" for row in mid)
                    override = _assert_ok(cell.run_af(
                        ["policy", "override", "provider_retry.max", "8", "--worktree", f"int-{run.run_id}"],
                        cwd=run.ws_path,
                        env={"AF_HUMAN_SURFACE": "1"},
                    ))
                    [foreign] = harness.parse_report(override)["appended"]
                finally:
                    signal.pidfd_send_signal(pidfd, signal.SIGCONT)
            finally:
                os.close(pidfd)
            stdout, stderr = proc.communicate(timeout=90)
            if partial:
                assert proc.returncode == 1 and "injected fault: verify.provisioned" in stderr, stderr
                report = json.loads(stdout)
                assert report == {"appended": [row["seq"] for row in mid]}, report
            else:
                report = harness.parse_report(subprocess.CompletedProcess(proc.args, proc.returncode, stdout, stderr))
        assert fault_log.read_text().count("reexec ") == 1
        final = harness.ledger_records(cell.repo.common, run.run_id)[initial:]
        assert foreign in {row["seq"] for row in final}
        assert report["appended"] == [row["seq"] for row in final if row["seq"] != foreign], (report, stderr)
        assert sum(row["type"] == "evidence.tree" for row in final) == 1


def test_continue_reexec_preserves_appends_on_sigterm(tmp_path: Path, delegate_service: DelegateService, monkeypatch):
    _root, seam = _configure_delegate_reexec_env(tmp_path, delegate_service, monkeypatch)

    files = {".agent-flow/team.yaml": "schema: 1\npolicy_envelope:\n  override_max: {provider_retry.max: 8}\n"}
    with scenario.open_cell(tmp_path / "sigterm", done_capable=True, extra_files=files) as cell:
        run = cell.start_run(origin="card:k16-sigterm")
        assert run.run_id and run.ws_path
        scenario.prepare_work_handoff(cell, run.run_id, run.ws_path)
        initial = len(harness.ledger_records(cell.repo.common, run.run_id))
        fault_log = tmp_path / "sigterm.faults"
        faults = {
            "AF_TEST_FAULT_LOG": str(fault_log),
            "AF_TEST_BUDGET_PAUSE": "after_review_return",
        }
        cmd = [str(seam), "continue", "--run", run.run_id]
        with _login_scope(cmd, cell.env(faults), run.ws_path, transient=False) as (proc, _):
            hit = harness.wait_fault(fault_log, "verify.unlocked", timeout=30)
            pidfd = os.pidfd_open(hit.pid)
            try:
                stat = Path(f"/proc/{hit.pid}/stat")
                harness.wait_until(
                    lambda: (
                        (state := stat.read_text().rsplit(")", 1)[1].split()[0]) in {"T", "t"},
                        f"process state: {state}",
                    ),
                    timeout_s=30,
                )
                mid = harness.ledger_records(cell.repo.common, run.run_id)[initial:]
                assert any(row["type"] == "evidence.verify" for row in mid)
                assert not any(row["type"] == "run.done" for row in mid)
                override = _assert_ok(cell.run_af(
                    ["policy", "override", "provider_retry.max", "8", "--worktree", f"int-{run.run_id}"],
                    cwd=run.ws_path,
                    env={"AF_HUMAN_SURFACE": "1"},
                ))
                [foreign] = harness.parse_report(override)["appended"]
                os.kill(proc.pid, signal.SIGTERM)
                harness.wait_until(
                    lambda: (_sigterm_pending_for(hit.pid), "waiting for SIGTERM forward"),
                    timeout_s=5,
                    interval_s=0.02,
                )
            finally:
                signal.pidfd_send_signal(pidfd, signal.SIGCONT)
                os.close(pidfd)
            stdout, stderr = proc.communicate(timeout=30)
            assert proc.returncode == 130, (proc.returncode, stdout, stderr)
            report = json.loads(stdout.splitlines()[0])
        assert fault_log.read_text().count("reexec ") == 1
        final = harness.ledger_records(cell.repo.common, run.run_id)[initial:]
        assert foreign in {row["seq"] for row in final}
        assert not any(row["type"] == "run.done" for row in final)
        assert report == {"appended": [row["seq"] for row in final if row["seq"] != foreign]}, (report, stderr)


def test_matrix_run_column_as_user(tmp_path: Path, delegate_service: DelegateService):
    assert os.getuid() != 0, "K16 matrix must run as a regular user"
    af_bin = harness.default_af_bin()
    _state_root, _home, init_env = _delegate_env(tmp_path)
    root = _init_delegate(delegate_service, af_bin, init_env, tmp_path, tmp_path)
    (matrix_bin,) = delegate_service.executables
    seams_dir = tmp_path / "matrix-seams"
    seams_dir.mkdir()
    matrix_seam_bin = delegate_service.executable(harness.seam_af_bin(), seams_dir)
    matrix = Path(__file__).with_name("matrix") / "test_matrix_run.py"
    env = {
        **init_env,
        "AF_BIN": str(matrix_bin),
        "AF_SEAM_BIN": str(matrix_seam_bin),
        "AF_MATRIX_DELEGATED_ROOT": str(root),
    }
    res, _unit = _run_login(
        [sys.executable, "-m", "pytest", "-q", str(matrix.resolve()), "-k", "test_x"],
        env,
        Path(__file__).resolve().parents[2],
        timeout=1200,
    )
    _assert_ok(res)
    delegate_service.claim()
