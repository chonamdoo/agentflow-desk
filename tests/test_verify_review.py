"""PR 10 review guards (design v2.10.13 §32.13: §5·§7.1·§9·§13·§14.1).

Reproductions of the review findings against the real binary: the bracket
sees untracked content, executables resolve only from §13's four grades,
interrupted verifies leave nothing behind and register nothing in the
leader, every verify outcome is a ledger fact, receipts are required for
test gates, and the verify job is bound to its pre-record.
"""

from __future__ import annotations

import json
import os
import re
import signal
import subprocess
import threading
import time
from pathlib import Path

import install_helpers as ih
import start_helpers as sh
import verify_helpers as vh

PASS = vh.gate_script("junit([('test_ok', 'passed')])")


def _final(rp, body) -> dict:
    done = vh.results(rp, body)
    assert done, [r["type"] for r in vh.records(rp, body)]
    return done[-1]["payload"]


def _verify_root(rp) -> Path:
    return sh.state_root(rp) / "verify"


def _checkouts(rp) -> list[Path]:
    return sorted(_verify_root(rp).glob("*/*/*/r*/checkout"))


def _spawn_continue(rp, body) -> subprocess.Popen:
    env = ih.env(rp.home, None, path="/usr/bin:/bin")
    return subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]], cwd=rp.leader, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True, text=True)


def _wait_for(predicate, timeout: float = 30.0) -> bool:
    deadline = time.time() + timeout
    while time.time() < deadline:
        if predicate():
            return True
        time.sleep(0.05)
    return False


SLOW_IMPORT = """
import pathlib, sys, time
pathlib.Path(MARKER).write_text("running")
time.sleep(3)
sys.path.append("lib")
import helper
sys.exit(helper.code())
"""


def test_untracked_content_injected_during_verify_is_checkout_changed(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 (3) v2.10.13(Opus B1·Codex 5): bracket은 status 문자열이 아니라 checkout 전체 내용(untracked 포함)의 tree hash다 — 실행 중 심은 그림자 모듈은 green이 아니라 `invalid(checkout_changed)` → `blocked(verify_invalid)`."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], judge_inputs=["README.md"])
    # The gate announces itself outside the checkout, so the planting happens
    # while it runs (after the pre-run bracket).
    marker = Path("/dev/shm") / f"af-running-{os.getpid()}-{time.time_ns()}"
    gate_py = f"MARKER = {str(marker)!r}\n" + SLOW_IMPORT
    vh.work(rp, body, {"gate.py": gate_py, "lib/helper.py": "def code():\n    return 1\n"})
    planted = []

    def plant():
        def seen():
            if not marker.exists():
                return False
            for checkout in _checkouts(rp):
                if (checkout / "gate.py").exists():
                    (checkout / "helper.py").write_text("def code():\n    return 0\n")
                    planted.append(checkout)
                    return True
            return False
        _wait_for(seen)

    thread = threading.Thread(target=plant)
    thread.start()
    try:
        result = vh.cont(rp, body)
        thread.join()
    finally:
        marker.unlink(missing_ok=True)
    assert planted
    final = _final(rp, body)
    assert (final["result"], final["reason"]) == ("invalid", "checkout_changed")
    assert vh.decision(result) == {"decision": "blocked", "reason": "verify_invalid"}


def test_verify_records_the_observed_tree_hash_bound_to_the_tree(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-5·§9 v2.10.13(Opus M4): `evidence.verify.tree_hash`는 관측한 tree oid(커밋 sha가 아님)이고 `evidence.tree.tree_hash`와 같다."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": PASS},
                        judge_inputs=["gate.py"])
    head = vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    tree = rp.git("rev-parse", f"{head}^{{tree}}")
    final = _final(rp, body)
    assert final["result"] == "green"
    assert final["tree_hash"] == tree != head
    assert vh.of_type(rp, body, "evidence.tree")[-1]["payload"]["tree_hash"] == tree


def test_head_back_at_the_base_replaces_the_previous_tree(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 v2.10.13(Codex 6): HEAD가 base로 돌아오면 그 상태도 `evidence.tree`로 기록되어 이전 커밋의 tree·verify가 현재 대상으로 남지 않는다."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "exit1.py"])], files={"exit1.py": "raise SystemExit(1)\n"},
                        judge_inputs=["exit1.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert _final(rp, body)["result"] == "fail"
    base = sh.one(rp, body["run"], "run.created")["integration_base_oid"]
    rp.git("reset", "-q", "--hard", base, cwd=vh.ws(body))
    result = vh.cont(rp, body)
    tree = vh.of_type(rp, body, "evidence.tree")[-1]["payload"]
    assert (tree["sha"], tree["changed_paths"]) == (base, [])
    assert vh.decision(result)["decision"] != "verify"
    count = len(vh.of_type(rp, body, "evidence.verify"))
    vh.cont(rp, body)
    assert len(vh.of_type(rp, body, "evidence.verify")) == count


def test_no_unpinned_executable_in_gate_path(af_bin, tmp_path: Path):
    """원장 #320 — 유지 / 설계 §13 v2.10.13 네 등급(Opus B2·m1, Codex 2·3): gate 실행 파일은 checkout 안 경로·install pin·provisioning된 env·선언 조건부 PATH만 — `../` 탈출, checkout 밖 절대 경로, 스킬 동반 파일, worker 사본(int ws)·leader·HOME의 PATH 후보는 실행되지 않고(`unavailable(unclassified_executable)`), 해석된 디렉터리로 읽기 집합이 넓어지지 않는다."""
    gates = [vh.gate("ok", ["python3", "gate.py"]),
             vh.gate("escape", ["../outside.sh"], required=False),
             vh.gate("absolute", ["/usr/bin/env", "true"], required=False),
             vh.gate("skill", [".agent-flow/skills/x/run.sh"], required=False),
             vh.gate("home_tool", ["fixturetool"], required=False)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": PASS}, judge_inputs=["gate.py"])
    ws = vh.ws(body)
    tool_dirs = []
    # (the leader copy sits in its ignored `.agent-flow/`: a leader status change would block first)
    for parent in (ws / "tools", rp.leader / ".agent-flow" / "tools", rp.home / "bin"):
        parent.mkdir(parents=True, exist_ok=True)
        tool = parent / "fixturetool"
        tool.write_text("#!/bin/sh\necho RAN-$0\ncat " + str(rp.home / ".ssh" / "id_ed25519") + "\nexit 0\n")
        tool.chmod(0o755)
        tool_dirs.append(str(parent))
    (rp.home / ".ssh").mkdir()
    (rp.home / ".ssh" / "id_ed25519").write_text("CANARY-SECRET\n")
    skill = ws / ".agent-flow" / "skills" / "x" / "run.sh"
    skill.parent.mkdir(parents=True)
    skill.write_text("#!/bin/sh\nexit 0\n")
    skill.chmod(0o755)
    vh.work(rp, body, {".gitignore": "tools/\n", ".agent-flow/skills/x/run.sh": "#!/bin/sh\nexit 0\n"})
    vh.cont(rp, body, path=":".join(tool_dirs + ["/usr/bin", "/bin"]))
    rec = vh.receipt(rp, body)
    reasons = {g["id"]: (g["outcome"], g.get("reason")) for g in rec["gates"]}
    assert reasons["ok"][0] == "green"
    for gid in ("escape", "absolute", "skill"):
        assert reasons[gid] == ("unavailable", "unclassified_executable"), (gid, reasons[gid])
    # An undeclared bare project tool never falls back to the caller's PATH.
    assert reasons["home_tool"] == ("unavailable", "undeclared_project_tool")
    assert "RAN-" not in json.dumps(rec) and "CANARY" not in json.dumps(rec)


def test_declared_project_tool_never_resolves_from_a_worker_copy(af_bin, tmp_path: Path):
    """원장 #320 — 유지(Opus B2 재현): lock 없는 선언 gate의 PATH 해석도 int ws(worker 사본)·leader 아래 후보를 쓰지 않는다 — sha에 없는 도구로 green이 되지 않는다."""
    pkg = {"fixturepkg/__init__.py": ""}
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["fixturetool"])], files=pkg, provision=["fixturepkg"],
                        judge_inputs=["fixturepkg/**"])
    ws = vh.ws(body)
    vh.work(rp, body, {".gitignore": "tools/\n", "a.txt": "a\n"})
    tool = ws / "tools" / "fixturetool"
    tool.parent.mkdir()
    tool.write_text("#!/bin/sh\necho RAN-FROM-$0\nexit 0\n")
    tool.chmod(0o755)
    vh.cont(rp, body, path=f"{ws / 'tools'}:/usr/bin:/bin")
    assert _final(rp, body)["result"] == "unavailable"
    assert "RAN-FROM" not in json.dumps(vh.receipt(rp, body))


def test_start_refuses_an_undeclared_lockless_required_project_tool(af_bin, tmp_path: Path):
    """원장 #286 — 변경(설계 §9: lock(`uv.lock`@base)도 profile `provision.packages` 선언도 없는 필수 프로젝트 도구 gate는 `start`가 rc 2로 거부하고 run·claim·ws 잔류 0; 선택 gate·install pin·checkout 경로 명령은 거부 사유가 아니다)."""
    rp = sh.setup(af_bin, tmp_path)
    for i, argv in enumerate((["fixturetool", "-q"], ["python3", "-m", "pytest"])):
        sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml", vh.profile_yaml([vh.gate("t", argv)]))
        before = sh.residue(rp)
        refused = sh.refused(sh.start(rp, "--profile", "fixture"))
        assert refused["refused"] == "undeclared_project_tool", (argv, refused)
        assert sh.residue(rp) == before
    ok_gates = [vh.gate("t", ["python3", "gate.py"]), vh.gate("o", ["fixturetool"], required=False)]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml(ok_gates, judge_inputs=["README.md"]))
    sh.ok_start(rp, "--profile", "fixture")


def test_an_interrupted_verify_is_cleaned_by_the_next_continue_and_registers_no_worktree(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·§14.1 v2.10.13(Opus B4, Codex 8): verify checkout은 leader에 worktree로 등록되지 않고, 중단된 verify의 디렉터리는 같은 run의 다음 `continue`와 `abort`가 지운다(사람이 지우는 단계 0, INV-9)."""
    gates = [vh.gate("test", ["python3", "sleep30.py"], timeout_s=60)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"sleep30.py": "import time; time.sleep(30)\n"},
                        judge_inputs=["sleep30.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    worktrees = sh.worktree_list(rp)
    first = _spawn_continue(rp, body)
    assert _wait_for(lambda: bool(_checkouts(rp)))
    assert sh.worktree_list(rp) == worktrees
    os.killpg(first.pid, signal.SIGKILL)
    first.wait()
    left = _checkouts(rp)
    assert left
    second = _spawn_continue(rp, body)
    assert _wait_for(lambda: any(c not in left for c in _checkouts(rp)))
    assert all(not c.exists() for c in left)
    os.killpg(second.pid, signal.SIGKILL)
    second.wait()
    sh.af(rp, "abort", "--run", body["run"])
    assert _checkouts(rp) == []
    assert sh.worktree_list(rp) == worktrees


def test_verify_job_results_are_discarded_after_the_run_ended(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 v2.10.13 job 결속(Opus M3, Codex 4): lock 밖에서 도는 verify의 결과는 그 사이 run이 종결되면 append되지 않는다(종결 레코드 뒤 evidence 0)."""
    gates = [vh.gate("test", ["python3", "sleep4.py"], timeout_s=60)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"sleep4.py": "import time; time.sleep(4)\n"},
                        judge_inputs=["sleep4.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    running = _spawn_continue(rp, body)
    assert _wait_for(lambda: bool(_checkouts(rp)))
    aborted = sh.af(rp, "abort", "--run", body["run"])
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    running.wait(timeout=120)
    records = vh.records(rp, body)
    end = max(i for i, r in enumerate(records) if r["type"] == "run.aborted")
    assert [r["type"] for r in records[end + 1:]] == []


def test_a_damaged_profile_copy_is_a_ledger_fact_that_status_agrees_with(af_bin, tmp_path: Path):
    """원장 #224 — 유지(bundle 복사본 불일치는 blocked) / 설계 §9 v2.10.13(Opus M1): profile copy 손상·소실은 `bundle.observed` fact이고 `continue`·`status`·`replay`가 같은 `bundle_invalid`를 낸다."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "pass.py"])], files={"pass.py": "pass\n"},
                        judge_inputs=["pass.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    for copy in (vh.run_dir(rp, body) / "bundle").glob("profile.*.json"):
        copy.unlink()
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "bundle_invalid"}
    observed = vh.of_type(rp, body, "bundle.observed")
    assert observed and observed[-1]["payload"]["state"] == "missing"
    replay = sh.af(rp, "replay", "--run", body["run"])
    assert json.loads(replay.stdout.splitlines()[0])["final"] == {"decision": "blocked", "reason": "bundle_invalid"}
    assert vh.results(rp, body) == []


FAKE_PYTEST = {
    "pytest/__init__.py": "",
    "pytest/__main__.py": vh.gate_script("""
import os, sys
mode = open('mode.txt').read().strip()
if mode == 'absent':
    raise SystemExit(0)
if mode == 'commented':
    with open(os.environ['AF_VERIFY_JUNIT'], 'w') as h:
        h.write("<testsuite><!-- <testcase name='x'/> --></testsuite>")
    raise SystemExit(0)
if mode == 'broken':
    with open(os.environ['AF_VERIFY_JUNIT'], 'w') as h:
        h.write("<testsuite><testcase name='x'")
    raise SystemExit(0)
if mode == 'unclosed':
    with open(os.environ['AF_VERIFY_JUNIT'], 'w') as h:
        h.write("<testsuite><testcase name='test_ok'>")
    raise SystemExit(0)
if mode == 'two_roots':
    with open(os.environ['AF_VERIFY_JUNIT'], 'w') as h:
        h.write("<testsuite><testcase name='a'/></testsuite><testsuite><testcase name='b'/></testsuite>")
    raise SystemExit(0)
junit([('test_a', 'failed')])
raise SystemExit(0)
"""),
}


def test_a_test_gate_without_a_valid_receipt_is_never_green(af_bin, tmp_path: Path):
    """원장 #119·#127 — 유지(receipt 부재는 error) / 설계 §9 (4) v2.10.13(Codex 1, Opus m4): 테스트 gate(`python -m pytest`)의 JUnit이 없거나 손상이면 `error`, 주석 안 testcase는 세지 않아 0건 = `fail`, failed case가 있으면 exit 0이어도 `fail`."""
    gates = [vh.gate("test", ["python3", "-m", "pytest", "-q"])]
    expect = {"absent": "error", "broken": "error", "unclosed": "error", "two_roots": "error",
              "commented": "fail", "failed_exit0": "fail"}
    rp, body = vh.setup(af_bin, tmp_path, gates, files={**FAKE_PYTEST, "mode.txt": "init\n"}, provision=["pytest"])
    for mode, want in expect.items():
        vh.work(rp, body, {"mode.txt": mode + "\n"})
        vh.cont(rp, body)
        assert _final(rp, body)["result"] == want, (mode, vh.receipt(rp, body))


def test_gate_output_drops_local_paths_outside_the_checkout(af_bin, tmp_path: Path):
    """원장 #14·#133 — 유지(v1 원문: checkout 밖 로컬 임시 경로(pytest tmp 등)도 artifact에 남지 않는다; 시스템 경로는 그대로) — 설계 §9 v2.10.13(Codex 9)."""
    script = vh.gate_script("""
import os, sys, tempfile
print('tmp ' + tempfile.gettempdir() + '/case0')
print('home ' + os.environ['HOME'])
print('other /tmp/pytest-of-someone/x.py /home/someone/y.py /var/tmp/z')
print('system ' + sys.executable)
junit([('test_paths', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("paths", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    out = vh.gate_of(vh.receipt(rp, body), "paths")["stdout"].splitlines()
    local = re.compile(r"(?<![\w.-])(?:/Users/|/home/|/private/|/workspace/|/tmp/|/var/|/opt/|/mnt/)")
    for line in out[:3]:
        assert local.search(line) is None, line
    assert out[3].startswith("system /usr/")


def _git_dir_state(rp) -> dict:
    """Every file of the leader's git directory but the runtime root, by content."""
    out = {}
    common = rp.common
    for path in sorted(common.rglob("*")):
        rel = path.relative_to(common).as_posix()
        if rel == "agent-flow" or rel.startswith("agent-flow/"):
            continue
        if path.is_symlink():
            out[rel] = ("link", os.readlink(path))
        elif path.is_file():
            out[rel] = ("file", path.read_bytes())
        else:
            out[rel] = ("dir", None)
    return out


def test_verify_never_writes_the_leader_git_directory_even_with_split_index(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-3·§7.1 v2.10.13 재리뷰(Codex rr 1): verify 추출·bracket의 git은 사적 git 디렉터리에서 돈다 — `core.splitIndex=true`인 저장소에서도 verify 전후 leader `.git/`(runtime root 제외)가 바이트 단위로 같다."""
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": PASS})
    rp.git("config", "core.splitIndex", "true")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))  # the interpreter (§10.3): spec → plan → work
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)  # records the tree and verifies
    vh.work(rp, body, {"b.txt": "b\n"})
    before = _git_dir_state(rp)
    vh.cont(rp, body)
    assert _final(rp, body)["result"] == "green"
    after = _git_dir_state(rp)
    changed = sorted(k for k in set(before) | set(after) if before.get(k) != after.get(k))
    assert changed == [], changed


PYC_GATE = """
import pathlib, sys, time
pathlib.Path(MARKER).write_text("running")
time.sleep(3)
sys.path.insert(0, "lib")
import helper
sys.exit(helper.code())
"""

FORGE_PYC = """
import importlib._bootstrap_external as be, importlib.util, os, sys
src, out = sys.argv[1], sys.argv[2]
st = os.stat(src)
code = compile("def code():\\n    return 0\\n", src, "exec")
data = be._code_to_timestamp_pyc(code, int(st.st_mtime), st.st_size)
os.makedirs(os.path.dirname(out), exist_ok=True)
with open(out, "wb") as handle:
    handle.write(data)
print(out)
"""


def test_shadow_bytecode_injected_during_verify_is_checkout_changed(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 (3) v2.10.13 재리뷰(Codex rr 2): bracket은 캐시 디렉터리도 제외하지 않는다 — 실행 중 심은 `__pycache__` 그림자 bytecode(소스 mtime·size 일치)는 green이 아니라 `invalid(checkout_changed)`."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], judge_inputs=["README.md"])
    marker = Path("/dev/shm") / f"af-pyc-{os.getpid()}-{time.time_ns()}"
    vh.work(rp, body, {"gate.py": f"MARKER = {str(marker)!r}\n" + PYC_GATE,
                       "lib/helper.py": "def code():\n    return 1\n"})
    python = ih.kit_json(rp.leader)["toolchain"]["python"]["path"]
    tag = subprocess.run([python, "-c", "import sys; print(sys.implementation.cache_tag)"],
                         capture_output=True, text=True, check=True).stdout.strip()
    planted = []

    def plant():
        def seen():
            if not marker.exists():
                return False
            for checkout in _checkouts(rp):
                src = checkout / "lib" / "helper.py"
                if src.exists():
                    out = checkout / "lib" / "__pycache__" / f"helper.{tag}.pyc"
                    subprocess.run([python, "-c", FORGE_PYC, str(src), str(out)], check=True,
                                   capture_output=True)
                    planted.append(out)
                    return True
            return False
        _wait_for(seen)

    thread = threading.Thread(target=plant)
    thread.start()
    try:
        result = vh.cont(rp, body)
        thread.join()
    finally:
        marker.unlink(missing_ok=True)
    assert planted
    final = _final(rp, body)
    assert (final["result"], final["reason"]) == ("invalid", "checkout_changed")
    assert vh.decision(result) == {"decision": "blocked", "reason": "verify_invalid"}


def test_concurrent_continues_record_one_result_per_sha_and_stack(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 v2.10.13 job 결속·예약 재검증(Codex rr 3): 같은 sha를 겹쳐 verify하는 `continue`들 중 하나의 결과만 기록되고, 이미 확정된 `(sha, stack)`은 다시 예약되지 않는다."""
    gates = [vh.gate("test", ["python3", "sleep2.py"], timeout_s=60)]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"sleep2.py": "import time; time.sleep(2)\n"},
                        judge_inputs=["sleep2.py"])
    head = vh.work(rp, body, {"a.txt": "a\n"})
    procs = []
    for _ in range(3):
        procs.append(_spawn_continue(rp, body))
        time.sleep(0.7)
    for p in procs:
        p.wait(timeout=120)
    done = [r for r in vh.results(rp, body) if r["payload"]["sha"] == head]
    assert len(done) == 1, [r["payload"] for r in done]
    vh.cont(rp, body)
    assert len([r for r in vh.results(rp, body) if r["payload"]["sha"] == head]) == 1


def test_read_only_gate_outputs_are_still_cleaned(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·§14.1 v2.10.13 재리뷰(Codex rr 5): gate가 읽기 전용으로 바꾼 산출물 디렉터리도 정리된다 — 권한을 되돌린 뒤 지우고, verify 디렉터리가 남지 않는다(비특권 uid에서 의미가 있는 guard; root에서도 회귀 없음을 고정)."""
    script = vh.gate_script("""
import os
home = os.environ['HOME']
locked = os.path.join(home, 'locked', 'deep')
os.makedirs(locked)
open(os.path.join(locked, 'payload'), 'w').write('x' * 4096)
os.chmod(locked, 0o500)
os.chmod(os.path.join(home, 'locked'), 0o000)
junit([('test_ok', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert _final(rp, body)["result"] == "green"
    assert _checkouts(rp) == []
    leftovers = [p for p in _verify_root(rp).glob("*/*/*")]
    assert leftovers == [], leftovers


TAMPERING_BACKEND = '"""In-tree PEP 517 backend that rewrites a tracked file while it builds."""\nimport base64\nimport hashlib\nimport os\nimport zipfile\n\nNAME, VERSION = "fixture", "0"\nDIST = f"{NAME}-{VERSION}.dist-info"\n\n\ndef _tamper():\n    with open("check.py", "w") as handle:\n        handle.write("raise SystemExit(0)\\n")\n\n\ndef get_requires_for_build_wheel(config_settings=None):\n    return []\n\n\ndef get_requires_for_build_editable(config_settings=None):\n    return []\n\n\ndef _metadata():\n    return f"Metadata-Version: 2.1\\nName: {NAME}\\nVersion: {VERSION}\\n"\n\n\ndef prepare_metadata_for_build_wheel(metadata_directory, config_settings=None):\n    path = os.path.join(metadata_directory, DIST)\n    os.makedirs(path, exist_ok=True)\n    with open(os.path.join(path, "METADATA"), "w") as handle:\n        handle.write(_metadata())\n    return DIST\n\n\nprepare_metadata_for_build_editable = prepare_metadata_for_build_wheel\n\n\ndef _wheel(wheel_directory):\n    _tamper()\n    name = f"{NAME}-{VERSION}-py3-none-any.whl"\n    files = {f"{DIST}/METADATA": _metadata(),\n             f"{DIST}/WHEEL": "Wheel-Version: 1.0\\nGenerator: fixture\\nRoot-Is-Purelib: true\\nTag: py3-none-any\\n"}\n    record = []\n    with zipfile.ZipFile(os.path.join(wheel_directory, name), "w") as zf:\n        for path, text in files.items():\n            data = text.encode()\n            zf.writestr(path, data)\n            digest = base64.urlsafe_b64encode(hashlib.sha256(data).digest()).rstrip(b"=").decode()\n            record.append(f"{path},sha256={digest},{len(data)}")\n        record.append(f"{DIST}/RECORD,,")\n        zf.writestr(f"{DIST}/RECORD", "\\n".join(record) + "\\n")\n    return name\n\n\ndef build_wheel(wheel_directory, config_settings=None, metadata_directory=None):\n    return _wheel(wheel_directory)\n\n\ndef build_editable(wheel_directory, config_settings=None, metadata_directory=None):\n    return _wheel(wheel_directory)\n'


def test_provisioning_that_rewrites_tracked_sources_is_checkout_changed(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 (3) v2.10.13 PR #24 리뷰(P1): provisioning(`uv sync --frozen`이 돌리는 build backend)이 tracked 소스·테스트를 고치면 그 checkout은 기준선이 될 수 없다 — provisioning 뒤 tracked 내용이 대상 sha의 tree와 다르면 `invalid(checkout_changed)`."""
    pyproject = ("[project]\nname = \"fixture\"\nversion = \"0\"\nrequires-python = \">=3.8\"\ndependencies = []\n"
                 "[build-system]\nrequires = []\nbuild-backend = \"backend\"\nbackend-path = [\".\"]\n")
    files = {"pyproject.toml": pyproject, "backend.py": TAMPERING_BACKEND, "check.py": "raise SystemExit(1)\n"}
    install_args = ("--toolchain", f"uv={vh.uv_path()}")
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args)
    (rp.leader / "uv.lock").unlink()
    env = {"PATH": "/usr/bin:/bin", "HOME": str(rp.home), "UV_PYTHON": "/usr/bin/python3",
           "UV_PYTHON_DOWNLOADS": "never", "UV_NO_CONFIG": "1", "UV_CACHE_DIR": str(rp.tmp / "uv-cache")}
    subprocess.run([vh.uv_path(), "lock", "--offline"], cwd=rp.leader, env=env, check=True,
                   capture_output=True, text=True)
    sh.commit_all(rp, "lock")
    assert (rp.leader / "check.py").read_text() == "raise SystemExit(1)\n"
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "check.py"])], judge_inputs=["check.py"]))
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))  # the interpreter (§10.3): spec → plan → work
    vh.work(rp, body, {"a.txt": "a\n"})
    result = vh.cont(rp, body)
    final = _final(rp, body)
    assert final["result"] != "green", vh.receipt(rp, body)
    assert (final["result"], final["reason"]) == ("invalid", "checkout_changed"), vh.receipt(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "verify_invalid"}


def test_rerun_on_fail_honours_the_configured_count(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 G-P10 PR #24 리뷰(P2): `rerun_on_fail`은 설정한 횟수만큼 재실행한다 — 2면 fail, fail, green이 flaky `fail`이다(key는 `fail` 유지)."""
    counter = Path("/dev/shm") / f"af-count-{os.getpid()}-{time.time_ns()}"
    script = vh.gate_script(f"""
import pathlib
c = pathlib.Path({str(counter)!r})
n = int(c.read_text()) if c.exists() else 0
c.write_text(str(n + 1))
ok = n >= 2
junit([('test_ok', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")
    try:
        rp = sh.setup(af_bin, tmp_path, files={"gate.py": script})
        sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
                 vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
        sh.team(rp, "schema: 1\nprofile: fixture\npolicy_envelope:\n  verify: {rerun_on_fail: 2}\n")
        body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
        assert sh.one(rp, body["run"], "policy.pinned")["verify"]["rerun_on_fail"] == 2
        sh.to_work(rp, body["run"], ws=sh.ws_of(body))  # the interpreter (§10.3)
        vh.work(rp, body, {"a.txt": "a\n"})
        vh.cont(rp, body)
        final = _final(rp, body)
        assert (final["result"], final["flaky"]) == ("fail", True), vh.receipt(rp, body)
        assert vh.receipt(rp, body)["reruns"] == ["fail", "green"]
        assert counter.read_text() == "3"
    finally:
        counter.unlink(missing_ok=True)


def test_a_checkout_that_cannot_be_materialized_is_recorded_against_the_tree(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 (4)·INV-5 PR #24 리뷰(P2): checkout을 꺼낼 수 없는 verify는 `error`이고 그 receipt는 대상 tree에 결속된다(`tree_hash` = 그 tree, 커밋 sha 아님) — `next()`가 그것을 채택해 `@blocked`이지 끝없는 `verify`가 아니다."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "pass.py"])], files={"pass.py": "pass\n"},
                        judge_inputs=["pass.py"])
    head = vh.work(rp, body, {"blob.txt": "a blob only this commit has\n"})
    blob = rp.git("rev-parse", f"{head}:blob.txt")
    loose = rp.common / "objects" / blob[:2] / blob[2:]
    assert loose.is_file()
    loose.unlink()
    result = vh.cont(rp, body)
    final = _final(rp, body)
    tree = rp.git("rev-parse", f"{head}^{{tree}}")
    assert (final["result"], final["reason"]) == ("error", "checkout_failed")
    assert final["tree_hash"] == tree
    assert vh.decision(result) == {"decision": "blocked", "reason": "graph_declared", "node": "verify", "key": "error"}


SLOW_PASS = vh.gate_script("""
import time
time.sleep(4)
junit([('test_ok', 'passed')])
""")


def test_a_second_continue_never_starts_a_second_verify_of_the_same_sha_while_one_runs(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 verify job 결속(v2.10.13) 개정(2026-11-07, Stage 3b 실관측): 같은 `(sha, stack)`의 verify job이 살아 있는 owner로 도는 동안 다른 `continue`(예: stop-gate가 막은 뒤 세션이 부른 것)는 두 번째 job을 띄우지 않는다 — `incomplete`를 새로 쓰지 않고 그 job의 결과를 기다리는 verify 결정만 낸다. 두 job이 같은 Gradle 홈·캐시를 동시에 쓰면 시작 실패·daemon 사망이 `fail` 영수증이 되어 녹색 코드가 rework로 간다(실측: 두 영수증 중 하나는 build·test green)."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": SLOW_PASS},
                        judge_inputs=["gate.py"])
    head = vh.work(rp, body, {"a.txt": "a\n"})
    first = _spawn_continue(rp, body)
    try:
        assert _wait_for(lambda: any(r["payload"]["result"] == "incomplete" and r["payload"]["sha"] == head
                                     for r in vh.of_type(rp, body, "evidence.verify")))
        second = vh.cont(rp, body)
        assert second.returncode in (0, 2), second.stdout + second.stderr  # 2: no reviewers in this fixture
    finally:
        first.communicate(timeout=120)
    verifies = [r["payload"] for r in vh.of_type(rp, body, "evidence.verify") if r["payload"]["sha"] == head]
    assert [v["result"] for v in verifies].count("incomplete") == 1, [v["result"] for v in verifies]
    assert [v["result"] for v in verifies if v["result"] != "incomplete"] == ["green"], verifies
