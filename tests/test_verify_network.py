"""Verify gate network isolation (design §9 G-P8, §32.x feat/1b-network-gates).

``gates[].network: none|required`` (omitted = ``none``). ``start`` probes once
whether this host can give a process its own network namespace and pins the
run mode: ``run.created.verify_network = none_enforced`` (available) or
``inherit`` (not available, with ``verify_network_probe.errno`` and the
``W-NET`` banner). In a ``none_enforced`` run every ``none`` gate that runs
does so in a new network namespace with only ``lo``; when isolation is gone
at verify time the gate does not run at all
(``unavailable(network_isolation_unavailable)``). ``required`` gates inherit
the host network in either mode.

A host without network namespaces is reproduced with a seccomp filter that
makes ``unshare(2)`` fail with EPERM (the shape of a container runtime's
default profile) — the product has no test switch. What a gate observed is
read from its own output in the receipt; nothing here imports the
implementation.
"""

from __future__ import annotations

import json
import os
import platform
import subprocess
import sys
from pathlib import Path

import pytest

import install_helpers as ih
import start_helpers as sh
import verify_helpers as vh

# The gate prints what network it was given: its netns, its interfaces and
# whether a loopback connection works.
PROBE = vh.gate_script("""
import json, os, socket
def loopback():
    try:
        server = socket.socket()
        server.bind(("127.0.0.1", 0))
        server.listen(1)
        client = socket.create_connection(server.getsockname(), timeout=5)
        peer, _ = server.accept()
        client.sendall(b"ping")
        ok = peer.recv(4) == b"ping"
        for s in (client, peer, server):
            s.close()
        return ok
    except OSError as error:
        return "%s" % (error.errno,)
print("NET=" + json.dumps({"ns": os.readlink("/proc/self/ns/net"), "uid": os.getuid(),
                           "ifaces": sorted(name for _, name in socket.if_nameindex()),
                           "loopback": loopback()}, sort_keys=True))
junit([("test_net", "passed")])
""")

# seccomp: unshare(2) -> EPERM for the process and everything it starts.
# ONLY_PLAIN refuses only a plain unshare(CLONE_NEWNET) (what a process
# without CAP_SYS_ADMIN gets), so the user-namespace path is what is left.
NO_NETNS = r"""
import ctypes, os, struct, sys
ARCH = {"x86_64": (0xC000003E, 272), "aarch64": (0xC00000B7, 97)}
audit, nr = ARCH[os.uname().machine]
def ins(code, jt, jf, k):
    return struct.pack("HBBI", code, jt, jf, k)
ALLOW, EPERM, CLONE_NEWNET = 0x7FFF0000, 0x00050000 | 1, 0x40000000
head = [ins(0x20, 0, 0, 4), ins(0x15, 1, 0, audit), ins(0x06, 0, 0, ALLOW), ins(0x20, 0, 0, 0)]
if ONLY_PLAIN:
    body = [ins(0x15, 0, 3, nr), ins(0x20, 0, 0, 16), ins(0x15, 0, 1, CLONE_NEWNET),
            ins(0x06, 0, 0, EPERM), ins(0x06, 0, 0, ALLOW)]
else:
    body = [ins(0x15, 0, 1, nr), ins(0x06, 0, 0, EPERM), ins(0x06, 0, 0, ALLOW)]
prog = b"".join(head + body)
buf = ctypes.create_string_buffer(prog, len(prog))
class Fprog(ctypes.Structure):
    _fields_ = [("len", ctypes.c_ushort), ("filter", ctypes.c_void_p)]
fprog = Fprog(len(prog) // 8, ctypes.addressof(buf))
libc = ctypes.CDLL(None, use_errno=True)
if libc.prctl(38, 1, 0, 0, 0) != 0 or libc.prctl(22, 2, ctypes.byref(fprog), 0, 0) != 0:
    sys.exit("seccomp filter refused: errno %d" % ctypes.get_errno())
os.execv(TARGET, [TARGET, *sys.argv[1:]])
"""


def _needs_isolation() -> None:
    if not vh.host_isolates():
        pytest.skip("this host cannot create a network namespace (unshare -n / unshare -rn)")


def _needs_seccomp() -> None:
    if platform.machine() not in {"x86_64", "aarch64"}:
        pytest.skip("the seccomp fixture knows x86_64 and aarch64 only")


def _no_netns(tmp_path: Path, target: Path, *, only_plain: bool = False) -> Path:
    """A launcher of ``target`` under which ``unshare(2)`` fails with EPERM (``only_plain``: only
    ``unshare(CLONE_NEWNET)`` without a user namespace)."""
    path = tmp_path / "bin" / ("af-no-plain-netns" if only_plain else "af-no-netns")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(f"#!{sys.executable} -I\nTARGET = {str(target)!r}\nONLY_PLAIN = {only_plain!r}\n"
                    + NO_NETNS, encoding="utf-8")
    path.chmod(0o755)
    return path


def _filter_works(tmp_path: Path) -> None:
    probe = _no_netns(tmp_path / "check", Path("/usr/bin/unshare"))
    result = subprocess.run([str(probe), "-rn", "true"], capture_output=True, text=True, timeout=30)
    assert result.returncode != 0 and "Operation not permitted" in result.stderr, result.stderr
    plain = _no_netns(tmp_path / "check", Path("/usr/bin/unshare"), only_plain=True)
    result = subprocess.run([str(plain), "-n", "true"], capture_output=True, text=True, timeout=30)
    assert result.returncode != 0 and "Operation not permitted" in result.stderr, result.stderr


def _host_ns() -> str:
    return os.readlink("/proc/self/ns/net")


def _net(gate: dict) -> dict:
    return json.loads(gate["stdout"].split("NET=", 1)[1].splitlines()[0])


def _gates() -> list[dict]:
    return [vh.gate("isolated", ["python3", "probe.py"]),
            vh.gate("declared_none", ["python3", "probe.py"], network="none"),
            vh.gate("online", ["python3", "probe.py"], network="required")]


@pytest.mark.parametrize("path", ["direct", "user_namespace"])
def test_none_gates_run_without_network_and_required_gates_inherit_it(af_bin, tmp_path: Path, path):
    """원장 해당 없음 — 설계 §9 G-P8·§32.x `feat/1b-network-gates`: 지원 host의 run은 `run.created.verify_network: none_enforced`(`verify_network_probe.available: true`)이고, `network` 생략·`none` gate는 새 network namespace(인터페이스 `lo`뿐, loopback 동작) 안에서, `required` gate만 host network로 돈다. receipt는 gate마다 선언(`network`)과 효과(`network_effective`), 스택마다 `network_probe`를 기록한다. `user_namespace`: `CAP_SYS_ADMIN` 없는 `unshare(CLONE_NEWNET)` 거부(seccomp 재현)에서는 user namespace(항등 uid·gid 사상) 경로로 같은 격리를 얻는다."""
    _needs_isolation()
    launcher = None
    if path == "user_namespace":
        _needs_seccomp()
        _filter_works(tmp_path)
        launcher = _no_netns(tmp_path, ih.installed_binary(tmp_path / "leader"), only_plain=True)
        if subprocess.run([str(_no_netns(tmp_path / "check", Path("/usr/bin/unshare"), only_plain=True)),
                           "-rn", "true"], capture_output=True, timeout=30).returncode != 0:
            pytest.skip("this host has no unprivileged user namespaces (unshare -rn)")
    rp, body = vh.setup(af_bin, tmp_path, _gates(), files={"probe.py": PROBE}, start_binary=launcher,
                        judge_inputs=["probe.py"])
    created = sh.one(rp, body["run"], "run.created")
    assert created["verify_network"] == "none_enforced"
    assert created["verify_network_probe"] == {"available": True, "errno": None}
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body, binary=launcher)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    rec = vh.receipt(rp, body)
    assert rec["network_probe"] == {"available": True, "errno": None}
    uids = {gid: _net(vh.gate_of(rec, gid))["uid"] for gid in ("isolated", "online")}
    assert uids["isolated"] == uids["online"] == os.getuid(), uids
    host = _host_ns()
    for gid in ("isolated", "declared_none"):
        gate = vh.gate_of(rec, gid)
        assert gate["network"] == "none" and gate["network_effective"] == "none_enforced", gate
        seen = _net(gate)
        assert seen["ns"] != host, seen
        assert seen["ifaces"] == ["lo"], seen
        assert seen["loopback"] is True, seen
    online = vh.gate_of(rec, "online")
    assert online["network"] == "required" and online["network_effective"] == "inherit", online
    assert _net(online)["ns"] == host


def test_a_none_enforced_run_never_runs_a_none_gate_with_network(af_bin, tmp_path: Path):
    """원장 #382 — 유지(격리를 줄 수 없는 필수 gate는 실행 실패가 아니라 `unavailable` → `blocked(gate_unavailable)`, attempt·round 비소비; 선택 gate는 무영향) — 설계 §32.x `feat/1b-network-gates`: `none_enforced` run에서 verify 시점에 network namespace를 만들 수 없으면 `none` gate는 실행되지 않고(`exit_code`·출력 없음) `unavailable(network_isolation_unavailable)`이다 — host network로 대신 돌지 않는다. 같은 스택의 `required` gate는 선언대로 돈다. 격리가 돌아오면 같은 run이 `continue`로 전진한다(resume-closed)."""
    _needs_isolation()
    _needs_seccomp()
    _filter_works(tmp_path)
    gates = [vh.gate("isolated", ["python3", "probe.py"]),
             vh.gate("optional_none", ["python3", "probe.py"], required=False),
             vh.gate("online", ["python3", "probe.py"], network="required")]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"probe.py": PROBE}, judge_inputs=["probe.py"])
    assert sh.one(rp, body["run"], "run.created")["verify_network"] == "none_enforced"
    vh.work(rp, body, {"a.txt": "a\n"})
    blocked = vh.cont(rp, body, binary=_no_netns(tmp_path, rp.binary))
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    assert vh.decision(blocked) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert vh.results(rp, body)[-1]["payload"]["result"] == "unavailable"
    rec = vh.receipt(rp, body)
    assert rec["network_probe"]["available"] is False and rec["network_probe"]["errno"] == "EPERM", rec["network_probe"]
    for gid in ("isolated", "optional_none"):
        gate = vh.gate_of(rec, gid)
        assert gate["outcome"] == "unavailable" and gate["reason"] == "network_isolation_unavailable", gate
        assert gate["network_effective"] is None and gate["exit_code"] is None and gate["stdout"] == "", gate
    online = vh.gate_of(rec, "online")
    assert online["outcome"] == "green" and online["network_effective"] == "inherit", online
    assert _net(online)["ns"] == _host_ns()
    assert vh.consuming(rp, body) == []
    # Isolation is back: the same run re-runs the gates isolated and advances.
    again = vh.cont(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green", again.stdout + again.stderr
    assert vh.gate_of(vh.receipt(rp, body), "isolated")["network_effective"] == "none_enforced"
    assert vh.consuming(rp, body) == []


def test_a_host_without_network_namespaces_pins_inherit_and_says_so(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 G-P8("미지원 host는 `inherit` 기록")·§32.x `feat/1b-network-gates`: network namespace를 만들 수 없는 host의 `start`는 `run.created.verify_network: inherit`·`verify_network_probe {available: false, errno: EPERM}`와 배너 `W-NET`을 남긴다 — 조용한 상속이 아니다. 모드는 run pin이라 같은 run의 뒤 `continue`(격리 가능해진 뒤에도)는 probe 없이(`network_probe: null`) `none` gate를 host network로 돌리고 receipt에 `network_effective: inherit`로 적는다."""
    _needs_seccomp()
    _filter_works(tmp_path)
    launcher = _no_netns(tmp_path, ih.installed_binary(tmp_path / "leader"))
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("isolated", ["python3", "probe.py"])],
                        files={"probe.py": PROBE}, start_binary=launcher, judge_inputs=["probe.py"])
    created = sh.one(rp, body["run"], "run.created")
    assert created["verify_network"] == "inherit"
    assert created["verify_network_probe"] == {"available": False, "errno": "EPERM"}
    [net] = [b for b in body["banners"] if b["code"] == "W-NET"]
    assert "inherit" in net["text"] and "EPERM" in net["text"], net
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    rec = vh.receipt(rp, body)
    assert rec["network_probe"] is None
    gate = vh.gate_of(rec, "isolated")
    assert gate["network"] == "none" and gate["network_effective"] == "inherit", gate
    assert _net(gate)["ns"] == _host_ns()
