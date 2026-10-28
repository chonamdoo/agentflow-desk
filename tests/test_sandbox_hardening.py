"""Sandbox hardening guards from the PR 8 review (design §9 v2.10.2 (a)–(c), (f), G45).

Each guard reproduces the attack against the real ``af`` binary and judges
the observable effect. Guards that need a newer Landlock ABI than the host
offers skip with the reason; everything else fails rather than skips.
"""

from __future__ import annotations

import errno
import json
import os
import socket
import subprocess
import sys
import uuid
from pathlib import Path

import pytest

from sandbox_helpers import Layout, base_env, exec_args, installed_layout, kernel_landlock_abi, sandbox_exec, shell

PY = "/usr/bin/python3"
PROFILES = ("verify", "reviewer")


@pytest.fixture
def layout(af_bin: Path, tmp_path: Path) -> Layout:
    return installed_layout(af_bin, tmp_path)


def _inner_json(outcome: dict) -> dict:
    assert outcome["exit_code"] == 0, outcome
    return json.loads(outcome["stdout"].strip().splitlines()[-1])


TTY_PROBE = """
import fcntl, json, os, termios
report = {"sid_is_self": os.getsid(0) == os.getpid()}
try:
    fd = os.open("/dev/tty", os.O_RDWR | os.O_NOCTTY)
except OSError as error:
    report["tty_open"] = error.errno
else:
    report["tty_open"] = "ok"
    try:
        fcntl.ioctl(fd, termios.TIOCSTI, b"x")
        report["tiocsti"] = "ok"
    except OSError as error:
        report["tiocsti"] = error.errno
print(json.dumps(report))
"""

# Runs ``af`` as the session leader of a fresh pty (Python ``pty``), so the
# supervisor has a controlling terminal the sandboxed process could inherit.
PTY_HARNESS = """
import json, os, pty, sys
control_file = sys.argv[1]
pid, master = pty.fork()
if pid == 0:
    try:
        fd = os.open("/dev/tty", os.O_RDWR)
        os.close(fd)
        control = "ok"
    except OSError as error:
        control = error.errno
    with open(control_file, "w") as handle:
        handle.write(json.dumps(control))
    os.execv(sys.argv[2], sys.argv[2:])
chunks = []
while True:
    try:
        data = os.read(master, 65536)
    except OSError:
        break
    if not data:
        break
    chunks.append(data)
os.waitpid(pid, 0)
sys.stdout.write(b"".join(chunks).decode("utf-8", "replace"))
"""


@pytest.mark.parametrize("profile", PROFILES)
def test_sandboxed_process_has_no_controlling_tty_for_tiocsti_injection(af_bin: Path, layout: Layout, profile: str):
    """원장 해당 없음 — 설계 §9 v2.10.2 (a)(PR 8 리뷰 critical): `pre_exec`의 `setsid()`로 제어 tty가 없어 `/dev/tty` TIOCSTI 주입이 불가능하다.

    ``af`` runs as the session leader of a real pty, where opening
    ``/dev/tty`` succeeds (control). The sandboxed process leads its own
    session and cannot open ``/dev/tty`` at all, so no TIOCSTI reaches the
    supervisor's terminal.
    """
    control_file = layout.root / "fixture-control.json"
    args = exec_args(af_bin, profile, layout, [PY, "-I", "-c", TTY_PROBE])
    result = subprocess.run(
        [sys.executable, "-I", "-c", PTY_HARNESS, str(control_file), *args],
        cwd=layout.root,
        env=base_env(layout),
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    assert json.loads(control_file.read_text("utf-8")) == "ok", "control: af must own a controlling tty"
    # An injected byte would be echoed by the pty in front of the outcome line.
    lines = [line[line.index('{"abi"') :] for line in result.stdout.replace("\r", "").splitlines() if '{"abi"' in line]
    assert lines, result.stdout
    report = _inner_json(json.loads(lines[-1]))
    assert report["sid_is_self"] is True
    assert report["tty_open"] == errno.ENXIO
    assert "tiocsti" not in report


@pytest.mark.parametrize("profile", PROFILES)
def test_device_ioctl_is_not_granted(af_bin: Path, layout: Layout, profile: str):
    """원장 해당 없음 — 설계 §9 v2.10.2 (a): 장치 권리에 `IoctlDev`를 부여하지 않는다(ABI ≥ 5에서 장치 ioctl은 EACCES)."""
    abi = kernel_landlock_abi()
    if abi < 5:
        pytest.skip(f"Landlock ABI {abi} < 5 does not handle IOCTL_DEV")
    code = (
        "import fcntl, json, os, termios\n"
        "fd = os.open('/dev/null', os.O_RDWR)\n"
        "try:\n    fcntl.ioctl(fd, termios.TCGETS, bytes(64)); r = 'ok'\n"
        "except OSError as e:\n    r = e.errno\n"
        "print(json.dumps(r))\n"
    )
    outcome = sandbox_exec(af_bin, profile, layout, [PY, "-I", "-c", code])
    assert _inner_json(outcome) == errno.EACCES


@pytest.mark.parametrize("profile", PROFILES)
def test_sandbox_cannot_create_device_nodes(af_bin: Path, layout: Layout, profile: str):
    """원장 해당 없음 — 설계 §9 v2.10.2 (a): 쓰기 권리에 `MakeChar`·`MakeBlock`이 없고 capability도 비어 있다.

    ``mknod`` of a character or block device in writable scratch fails and
    leaves nothing behind; a FIFO in the same place still works (control),
    and the sandboxed process has an empty effective capability set.
    """
    script = "\n".join(
        [
            f"mknod '{layout.scratch}/fixture-char' c 1 3 2>/dev/null; echo char=$?",
            f"mknod '{layout.scratch}/fixture-block' b 7 0 2>/dev/null; echo block=$?",
            f"mkfifo '{layout.scratch}/fixture-fifo'; echo fifo=$?",
            "exec /bin/cat /proc/self/status",
        ]
    )
    outcome = shell(af_bin, profile, layout, script)
    assert outcome["exit_code"] == 0, outcome
    lines = outcome["stdout"].splitlines()
    codes = dict(line.split("=", 1) for line in lines if "=" in line and ":" not in line)
    assert codes["char"] != "0"
    assert codes["block"] != "0"
    assert codes["fifo"] == "0"
    assert not (layout.scratch / "fixture-char").exists()
    assert not (layout.scratch / "fixture-block").exists()
    status = dict(line.split(":", 1) for line in lines if ":" in line)
    assert int(status["CapEff"].strip(), 16) == 0
    assert int(status["CapPrm"].strip(), 16) == 0


def test_scope_denies_signals_and_abstract_sockets_outside_the_sandbox(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9 v2.10.2 (b): ABI ≥ 6이면 scope `Signal`·`AbstractUnixSocket`로 sandbox 밖 signal·abstract socket을 거부한다.

    Outside targets: a process the guard started and the supervisor ``af``
    itself (``$PPID``). Signalling a process started inside the sandbox
    still works (control); connecting to an abstract socket served outside
    is refused while the same connect from outside succeeds (control).
    """
    abi = kernel_landlock_abi()
    if abi < 6:
        pytest.skip(f"Landlock ABI {abi} < 6 has no scope; af reports scope:false and does not block (§9 (b))")
    name = f"fixture-abstract-{uuid.uuid4().hex}"
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind("\0" + name)
    server.listen(4)
    outside = subprocess.Popen(["sleep", "60"])
    try:
        probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        probe.connect("\0" + name)
        probe.close()
        connect = (
            "import json, socket, sys\n"
            "s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n"
            "try:\n    s.connect('\\0' + sys.argv[1]); r = 'ok'\n"
            "except OSError as e:\n    r = e.errno\n"
            "print(json.dumps(r))\n"
        )
        script = "\n".join(
            [
                f"kill -0 {outside.pid} 2>/dev/null; echo outside=$?",
                "kill -0 $PPID 2>/dev/null; echo supervisor=$?",
                "sleep 30 & kill $! 2>/dev/null; echo inside=$?",
                f"{PY} -I -c \"$1\" {name}",
            ]
        )
        outcome = sandbox_exec(af_bin, "reviewer", layout, ["/bin/sh", "-c", script, "sh", connect])
        assert outcome["exit_code"] == 0, outcome
        lines = outcome["stdout"].splitlines()
        codes = dict(line.split("=", 1) for line in lines if "=" in line)
        assert codes["outside"] != "0"
        assert codes["supervisor"] != "0"
        assert codes["inside"] == "0"
        assert json.loads(lines[-1]) == errno.EPERM
        assert outside.poll() is None, "the outside process must still be alive"
    finally:
        outside.kill()
        outside.wait()
        server.close()


def test_verify_runs_git_without_the_system_config(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9 v2.10.2 (f): `/etc/gitconfig`는 verify 읽기 집합 밖이고 verify env의 `GIT_CONFIG_NOSYSTEM=1`로 git이 동작한다.

    HOME points at scratch here as the verify path will (PR 10, G-P8); the
    guard isolates the system-config contract.
    """
    env = {**base_env(layout), "HOME": str(layout.scratch)}
    script = "git init -q fixture-repo && cd fixture-repo && git status --porcelain && echo git=ok"
    outcome = shell(af_bin, "verify", layout, script, env=env)
    assert outcome["exit_code"] == 0, outcome
    assert "git=ok" in outcome["stdout"]
    assert "/etc/gitconfig" not in outcome["stderr"]
    blocked = sandbox_exec(af_bin, "verify", layout, ["/bin/cat", "/etc/gitconfig"], env=env)
    assert blocked["exit_code"] != 0, "/etc/gitconfig stays outside the verify read set"


def test_proc_self_is_readable_only_by_the_directly_executed_process(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9 v2.10.2 (f)·G45(1a 한계): verify의 `/proc/self`는 직접 실행된 프로세스에만 성립한다.

    G45: the rule binds the first child's ``/proc/<pid>`` inode, so a
    descendant (``sh -c 'cat /proc/self/status'``) is refused. This guard
    pins today's behaviour with explicit assertions (not xfail); PR 10 will
    decide G45 and must change this guard together with the design.
    """
    direct = sandbox_exec(af_bin, "verify", layout, ["/bin/cat", "/proc/self/status"])
    assert direct["exit_code"] == 0, direct
    assert "NoNewPrivs" in direct["stdout"]
    descendant = shell(af_bin, "verify", layout, "cat /proc/self/status")
    assert descendant["exit_code"] != 0
    assert "Permission denied" in descendant["stderr"]


def test_unix_socket_by_pathname_is_not_mediated(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9 v2.10.2 (c): pathname unix socket `connect`는 Landlock이 중재하지 않는다(미차단 범위 고정; 주장은 파일시스템 쓰기 한정).

    Pins the documented gap: a pathname socket served outside the writable
    set is reachable from the reviewer sandbox. If a later ABI target starts
    mediating it, this guard and §9 (c)·§21 change together.
    """
    path = layout.outside / "fixture.sock"
    server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    server.bind(str(path))
    server.listen(4)
    try:
        code = (
            "import json, socket, sys\n"
            "s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)\n"
            "try:\n    s.connect(sys.argv[1]); r = 'ok'\n"
            "except OSError as e:\n    r = e.errno\n"
            "print(json.dumps(r))\n"
        )
        outcome = sandbox_exec(af_bin, "reviewer", layout, [PY, "-I", "-c", code, str(path)])
        assert _inner_json(outcome) == "ok"
    finally:
        server.close()
        os.unlink(path)
