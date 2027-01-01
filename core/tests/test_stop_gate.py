"""Profile gate mappings: phase values and the gate keys (#130·#132·#325, design §9; 1b `network` §32.x)."""

from __future__ import annotations

from pathlib import Path

import pytest

import decl_helpers as dh


def _profile_with_gate(gate_lines: str) -> str:
    return "id: probe\ngates:\n  - id: verify\n    command: [pytest, -q]\n" + gate_lines


def _gates(af_bin: Path, tmp_path: Path, gate_lines: str) -> list[dict]:
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(gate_lines))
    return dh.ok(dh.check(af_bin, "profile", path))["value"]["gates"]


@pytest.mark.parametrize("lines", ["", "    phase: null\n", "    phase: ''\n", "    phase: '   '\n"],
                         ids=["absent", "null", "empty", "blank"])
def test_missing_gate_phase_defaults_to_pre_commit(af_bin, tmp_path: Path, lines):
    """원장 #132 — 유지(phase 생략은 `pre-commit`; v1 `test_missing_phase_defaults_to_pre_commit`과 같은 입력)."""
    assert _gates(af_bin, tmp_path, lines)[0]["phase"] == "pre-commit"


@pytest.mark.parametrize("value", ["prepush", "pre_push", "PRE-COMMIT", "3", "true", "[pre-commit]"])
def test_unknown_gate_phase_is_rejected(af_bin, tmp_path: Path, value):
    """원장 #130 — 유지(미지 phase 값은 거부; #132 같은 계약. QA green은 `--phase all`만이라는 나머지 절은 PR 10 verify).

    Strings that are not one of the three phases, and non-strings, are
    refused with the file, line and gate.
    """
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(f"    phase: {value}\n"))
    message = dh.refused(dh.check(af_bin, "profile", path))
    assert message.startswith(f"{path}:5: gates[0] (probe:verify).phase: ")
    assert "must be one of pre-commit, pre-push, post-merge" in message


def test_gate_execution_and_ci_check_are_closed(af_bin, tmp_path: Path):
    """원장 #130 — 유지(gate 선언 값 검사: `execution ∈ {local, ci}`, ci gate는 `ci_check` 필수, local은 금지)."""
    cases = {
        "    execution: remote\n": "execution: must be one of local, ci",
        "    execution: ci\n": "ci_check: required when execution is ci",
        "    ci_check: pytest\n": "ci_check: only allowed when execution is ci",
    }
    for lines, expected in cases.items():
        path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(lines))
        assert expected in dh.refused(dh.check(af_bin, "profile", path)), lines


def test_gate_network_is_a_closed_declaration(af_bin, tmp_path: Path):
    """원장 #325 — 유지(키 집합에 1b 키 `network`만 추가) · #130 결(값 검사) — 설계 §9 G-P8·§32.x `feat/1b-network-gates`: `gates[].network`는 닫힌 `none|required`이고 `null`·빈 문자열·그 밖 값은 위치 진단으로 거부한다(오타가 조용히 기본값이 되지 않는다). 선언한 값은 정규형에 남고, 생략은 `none`이지만 정규형에 쓰지 않는다(기존 profile의 정규형·digest 불변). 키 오타(`networks`)는 unknown key."""
    for value in ("none", "required"):
        assert _gates(af_bin, tmp_path, f"    network: {value}\n")[0]["network"] == value
    assert "network" not in _gates(af_bin, tmp_path, "")[0]
    for value in ("null", "''", "inherit", "deny", "None", "true", "[none]"):
        path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(f"    network: {value}\n"))
        message = dh.refused(dh.check(af_bin, "profile", path))
        assert message.startswith(f"{path}:5: gates[0] (probe:verify).network: "), (value, message)
        assert "must be one of none, required" in message, (value, message)
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate("    networks: none\n"))
    message = dh.refused(dh.check(af_bin, "profile", path))
    assert "gates[0] (probe:verify): unknown keys: " in message and message.endswith(": networks"), message


@pytest.mark.parametrize("source", ["installed", "override", "variant"])
@pytest.mark.parametrize(("extra", "keys"), [
    ({"time_out_s": "1800", "phas": "pre-push"}, "phas, time_out_s"),
    ({"metadata": "{owner: qa}"}, "metadata"),
], ids=["typos", "metadata"])
def test_gate_mapping_rejects_unknown_keys(af_bin, tmp_path: Path, source, extra, keys):
    """원장 #325 — 유지(지원 7개 키 밖은 profile·gate·정렬된 키 목록(+ override·variant 파일 경로)을 담은 오류).

    The installed profile, its ``.local.yaml`` override and a
    ``gate_variants[i]`` entry follow the same rule.
    """
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    gate = "".join(f"    {k}: {v}\n" for k, v in extra.items())
    one = "  - id: verify\n    command: [pytest, -q]\n" + gate
    if source == "installed":
        broken = dh.write(profiles / "probe.yaml", "id: probe\ngates:\n" + one)
        where = "gates[0]"
    elif source == "override":
        dh.write(profiles / "probe.yaml", dh.PROFILE)
        broken = dh.write(profiles / "probe.local.yaml", "gates:\n" + one)
        where = "gates[0]"
    else:
        broken = dh.write(profiles / "probe.yaml", "id: probe\ngate_variants:\n  - tool: probe\n    gates:\n"
                          + "".join("  " + line + "\n" for line in one.splitlines()))
        where = "gate_variants[0].gates[0]"
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message.startswith(f"{broken}:")
    assert f"{where} (probe:verify): unknown keys: " in message
    assert message.endswith(f": {keys}")


@pytest.mark.parametrize("key", ["1", "~", "[metadata]"])
def test_gate_mapping_rejects_non_string_keys(af_bin, tmp_path: Path, key):
    """원장 #325 — 유지(문자열이 아닌 gate 키도 타입 오류가 아니라 위치 진단으로 거부)."""
    path = dh.write(tmp_path / "probe.yaml", _profile_with_gate(f"    {key}: unexpected\n"))
    assert dh.refused(dh.check(af_bin, "profile", path)) == (
        f"{path}:5: YAML mapping keys must be strings; merges are unsupported"
    )


@pytest.mark.parametrize("source", ["installed", "override"])
def test_gate_mappings_preserve_supported_fields(af_bin, tmp_path: Path, source):
    """원장 #325 — 유지(지원 7개 키의 값은 그대로 반영)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    gate = ("gates:\n  - id: verify\n    command: [pytest, -q]\n    required: false\n    phase: pre-push\n"
            "    timeout_s: 1800\n    execution: ci\n    ci_check: pytest\n")
    if source == "installed":
        dh.write(profiles / "probe.yaml", "id: probe\n" + gate)
    else:
        dh.write(profiles / "probe.yaml", dh.PROFILE)
        dh.write(profiles / "probe.local.yaml", gate)
    out = dh.ok(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert out["profile"]["gates"] == [{
        "id": "verify", "command": ["pytest", "-q"], "required": False, "phase": "pre-push",
        "timeout_s": 1800, "execution": "ci", "ci_check": "pytest",
    }]


def test_gate_ids_are_unique_and_commands_are_non_empty_argv(af_bin, tmp_path: Path):
    """원장 #325 — 유지(gate mapping 값 검사: 같은 id 두 번·빈 argv·문자열 명령은 거부 — 조용히 덮지 않는다)."""
    bodies = {
        "id: probe\ngates:\n  - {id: a, command: [x]}\n  - {id: a, command: [y]}\n": "duplicate gate id 'a'",
        "id: probe\ngates:\n  - {id: a, command: []}\n": "command: must be a non-empty list",
        "id: probe\ngates:\n  - {id: a, command: 'pytest -q'}\n": "command: expected a list",
    }
    for body, expected in bodies.items():
        path = dh.write(tmp_path / "probe.yaml", body)
        assert expected in dh.refused(dh.check(af_bin, "profile", path)), body


def test_unused_gate_variant_with_unknown_keys_is_rejected_even_when_local_gates_replace_it(af_bin, tmp_path: Path):
    """원장 #325 — 변경(G-P15 일반화, 설계 §32.7: v1은 local `gates`가 덮는 미사용 variant를 새로 검사하지 않았지만 v2는 선언 파일 전체가 strict — 미사용 variant의 오타도 거부)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    broken = dh.write(profiles / "probe.yaml", "id: probe\ngate_variants:\n  - tool: probe\n    gates:\n"
                      "      - {id: unused, command: ['false'], phas: pre-push}\n")
    dh.write(profiles / "probe.local.yaml", "gates:\n  - id: build\n    command: [./checks, custom]\n")
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message == f"{broken}:5: gate_variants[0].gates[0] (probe:unused): unknown keys: phas"


# --- the controller verify (design §9, §13 grades, §20.2 PR 10) ---------------------------------

import json  # noqa: E402
import os  # noqa: E402
import subprocess  # noqa: E402
import uuid  # noqa: E402

import boundary_helpers as bh  # noqa: E402
import install_helpers as ih  # noqa: E402
import ledger_fixture as lf  # noqa: E402
import start_helpers as sh  # noqa: E402
import verify_helpers as vh  # noqa: E402

PASS = vh.gate_script("junit([('test_ok', 'passed')])")
FAIL = vh.gate_script("junit([('test_ok', 'failed')])\nraise SystemExit(1)")


def _result(rp, body) -> dict:
    done = vh.results(rp, body)
    assert done, [r["type"] for r in vh.records(rp, body)]
    return done[-1]["payload"]


def _blocked_once(rp, body, reason: str) -> list[dict]:
    blocked = vh.of_type(rp, body, "run.blocked")
    assert [b["payload"]["reason"] for b in blocked] == [reason], blocked
    return blocked


def _uv_lock(rp: bh.Repo) -> None:
    """Lock the leader's dependency-free project offline with the pinned uv and python."""
    env = {"PATH": "/usr/bin:/bin", "HOME": str(rp.home), "UV_PYTHON": "/usr/bin/python3",
           "UV_PYTHON_DOWNLOADS": "never", "UV_NO_CONFIG": "1", "UV_CACHE_DIR": str(rp.tmp / "uv-cache")}
    subprocess.run([vh.uv_path(), "lock", "--offline"], cwd=rp.leader, env=env, check=True,
                   capture_output=True, text=True)


def _replay_final(af_bin: Path, leader: Path, home: Path, run: str) -> dict:
    result = subprocess.run([str(af_bin), "replay", "--run", run], cwd=leader, capture_output=True, text=True,
                            env={"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}, check=False)
    return json.loads(result.stdout.splitlines()[0])["final"]


def test_project_tool_runs_in_checkout_environment(af_bin, tmp_path: Path):
    """원장 #286 — 변경(r2 G4: Python gate 환경은 대상 sha에서 provisioning — `uv.lock`@sha → checkout에서 `uv sync --frozen`(pin된 uv·python, `UV_PYTHON_DOWNLOADS=never`), leader의 venv·editable install은 쓰지 않는다; 명시 argv는 변환하지 않는다; 실행한 도구는 `toolchain.observed`).

    The leader carries its own `.venv` whose `python` would announce itself;
    the gate's bare `python` must be the checkout's provisioned interpreter.
    """
    pyproject = "[project]\nname = \"fixture\"\nversion = \"0\"\nrequires-python = \">=3.8\"\ndependencies = []\n"
    install_args = ("--toolchain", f"uv={vh.uv_path()}")
    env_py = "import sys; print('PREFIX=' + sys.prefix)\n"
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": pyproject, "env.py": env_py}, install_args=install_args)
    (rp.leader / "uv.lock").unlink()  # the fixture placeholder; lock for real
    _uv_lock(rp)
    sh.commit_all(rp, "lock")
    fake = rp.leader / ".venv" / "bin" / "python"
    fake.parent.mkdir(parents=True)
    fake.write_text("#!/bin/sh\necho LEADER-VENV\n")
    fake.chmod(0o755)
    gates = [vh.gate("env", ["python", "env.py"])]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml(gates, judge_inputs=["env.py"]))
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--allow-dirty", "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"src/a.py": "a = 1\n"})
    vh.cont(rp, body)
    assert _result(rp, body)["result"] == "green", vh.receipt(rp, body)
    rec = vh.receipt(rp, body)
    assert rec["provisioning"]["kind"] == "uv_lock" and rec["provisioning"]["result"] == "ok"
    env_gate = vh.gate_of(rec, "env")
    assert env_gate["argv"] == ["python", "env.py"]
    assert "PREFIX=.venv" in env_gate["stdout"].splitlines()
    assert "LEADER-VENV" not in json.dumps(rec)
    tools = {r["payload"]["tool"] for r in vh.of_type(rp, body, "toolchain.observed")}
    assert {"uv", "python"} <= tools


def test_no_lock_required_gate_needs_profile_declaration_and_self_import(af_bin, tmp_path: Path):
    """원장 #286 — 변경(r2 G4: lock 없는 필수 gate의 프로젝트 도구는 profile `provision.packages[]` 선언이 있을 때만 쓰이고, 선언 패키지 전부의 `__file__`이 checkout 아래여야 한다(self-import) — 아니면 `unavailable` → `blocked(gate_unavailable)`, 비소비).

    `start` 거부(설계 §9 "선언이 없으면 start가 거부")가 첫 방어선(`test_verify_review.py::test_start_refuses_an_undeclared_lockless_required_project_tool`), verify 시점 `unavailable`이 둘째(v2.10.13).
    """
    # (b) Declared packages that import from the checkout run.
    pkg = {"fixturepkg/__init__.py": "", "fixturepkg/__main__.py": PASS}
    gates = [vh.gate("test", ["python3", "-m", "fixturepkg"])]
    rp2, body2 = vh.setup(af_bin, tmp_path / "b", gates, files=pkg, provision=["fixturepkg"],
                          judge_inputs=["fixturepkg/**"])
    vh.work(rp2, body2, {"a.txt": "a\n"})
    vh.cont(rp2, body2)
    assert _result(rp2, body2)["result"] == "green", vh.receipt(rp2, body2)
    assert vh.receipt(rp2, body2)["provisioning"]["kind"] == "declared"

    # (c) A declared package that does not resolve under the checkout: unavailable.
    rp3, body3 = vh.setup(af_bin, tmp_path / "c", gates, files=pkg, provision=["fixturepkg", "json"],
                          judge_inputs=["fixturepkg/**"])
    vh.work(rp3, body3, {"a.txt": "a\n"})
    result = vh.cont(rp3, body3)
    assert _result(rp3, body3)["result"] == "unavailable"
    assert vh.receipt(rp3, body3)["provisioning"]["result"] == "failed"
    assert vh.decision(result) == {"decision": "blocked", "reason": "gate_unavailable"}


def test_unavailable_required_gate_blocks_without_consuming_attempt(af_bin, tmp_path: Path):
    """원장 #382 — 유지(시작할 수 없는 필수 gate(ENOENT·exit 126/127)는 실패가 아니라 `unavailable` → `blocked(gate_unavailable)`, attempt·round 비소비·fix-loop 없음; 선택 gate의 unavailable은 판정에 무영향)."""
    gates = [vh.gate("missing", ["./no-such-tool"]),
             vh.gate("not_found", ["python3", "exit127.py"])]
    rp, body = vh.setup(af_bin, tmp_path / "req", gates, files={"exit127.py": "raise SystemExit(127)\n"},
                        judge_inputs=["exit127.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    first = vh.cont(rp, body)
    assert first.returncode == 2
    assert vh.decision(first) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert _result(rp, body)["result"] == "unavailable"
    rec = vh.receipt(rp, body)
    assert vh.gate_of(rec, "missing")["outcome"] == "unavailable"
    assert vh.gate_of(rec, "not_found")["outcome"] == "unavailable"
    assert vh.consuming(rp, body) == []
    _blocked_once(rp, body, "gate_unavailable")
    # Resume-closed: the same run re-evaluates; still blocked, nothing consumed, no second run.blocked.
    again = vh.cont(rp, body)
    assert vh.decision(again) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert vh.consuming(rp, body) == []
    _blocked_once(rp, body, "gate_unavailable")

    # An optional unavailable gate does not change the verdict.
    gates2 = [vh.gate("test", ["python3", "gate.py"]), vh.gate("extra", ["./no-such-tool"], required=False)]
    rp2, body2 = vh.setup(af_bin, tmp_path / "opt", gates2, files={"gate.py": PASS}, judge_inputs=["gate.py"])
    vh.work(rp2, body2, {"a.txt": "a\n"})
    vh.cont(rp2, body2)
    assert _result(rp2, body2)["result"] == "green"
    assert vh.gate_of(vh.receipt(rp2, body2), "extra")["outcome"] == "unavailable"


def test_self_reported_green_without_controller_verify_never_advances(af_bin, tmp_path: Path):
    """원장 #378 — 변경(hook이 관측한 exit 0 명령·스스로 쓴 `status: green`은 전진 근거가 아니다 → 제어기가 커밋 sha의 clean checkout에서 verify를 재실행한 결과만; 실패하는 gate는 worker의 green 주장과 무관하게 fail)."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": FAIL},
                        judge_inputs=["gate.py"])
    root = vh.ws(body)
    payload = bh.post_bash("python3 gate.py", root, stdout="1 passed\nstatus: green\n")
    assert bh.hook(rp, "spool-command-run", payload, cwd=root).returncode == 0
    before = vh.cont(rp, body)
    assert vh.results(rp, body) == []
    assert vh.decision(before)["decision"] != "advance"
    vh.work(rp, body, {"qa-status.md": "status: green\n", ".finished": "done\n"})
    after = vh.cont(rp, body)
    assert _result(rp, body)["result"] == "fail"
    assert vh.decision(after)["decision"] not in {"advance", "done", "review"}
    assert all(r["payload"]["result"] != "green" for r in vh.results(rp, body))


def test_ci_only_required_gate_runs_locally_in_stage1_and_is_never_deferred(af_bin, tmp_path: Path):
    """원장 #255 — 유지(r2 D4 (iii)·D6: 1단계는 `execution: ci` 필수 gate를 verify checkout에서 선언 command로 로컬 실행 — 유예 경로 없음, 실패는 fail, 통과는 green)."""
    gates = [vh.gate("test", ["python3", "gate.py"], execution="ci", ci_check="unit-tests")]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": FAIL}, judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert _result(rp, body)["result"] == "fail"
    ran = vh.gate_of(vh.receipt(rp, body), "test")
    assert (ran["execution"], ran["outcome"], ran["exit_code"]) == ("ci", "fail", 1)
    assert "defer" not in json.dumps(vh.records(rp, body))
    vh.work(rp, body, {"gate.py": PASS})
    vh.cont(rp, body)
    assert _result(rp, body)["result"] == "green"


def test_self_declared_behavior_preserving_never_skips_test_first(af_bin, tmp_path: Path):
    """원장 #255 — 유지(behavior-preserving 자기 선언(커밋 메시지·파일·spool)은 RED-first도 로컬 gate도 건너뛰게 하지 않는다 — 1단계 verify는 선언과 무관하게 같은 gate를 돌린다; `test_first` 결속 판정의 자기 선언 비입력은 af-evidence 단위 테스트가 고정).

    This guard pins the verify half: no worker declaration removes a gate.
    """
    gates = [vh.gate("test", ["python3", "gate.py"], execution="ci", ci_check="unit-tests")]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": FAIL}, judge_inputs=["gate.py"])
    vh.work(rp, body, {".agent-flow/change_kind": "behavior-preserving\n", "a.txt": "refactor\n"},
            message="refactor: behavior-preserving (ci-only test)")
    vh.cont(rp, body)
    assert _result(rp, body)["result"] == "fail"
    assert [g["id"] for g in vh.receipt(rp, body)["gates"]] == ["test"]


def test_verify_timeout_is_failure_not_green(af_bin, tmp_path: Path):
    """원장 #119·#127 — 유지(timeout된 gate는 optional이어도 green이 아니라 error; 선언 timeout이 상한이고 유한하다)."""
    gates = [vh.gate("test", ["python3", "gate.py"]),
             vh.gate("slow", ["python3", "sleep30.py"], required=False, timeout_s=1)]
    rp, body = vh.setup(af_bin, tmp_path, gates,
                        files={"gate.py": PASS, "sleep30.py": "import time; time.sleep(30)\n"},
                        judge_inputs=["gate.py", "sleep30.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    result = vh.cont(rp, body)
    final = _result(rp, body)
    assert final["result"] == "error"
    slow = vh.gate_of(vh.receipt(rp, body), "slow")
    assert (slow["timed_out"], slow["outcome"]) == (True, "error")
    assert vh.decision(result)["decision"] == "blocked"
    assert all(r["payload"]["result"] != "green" for r in vh.results(rp, body))


def test_verify_runs_installed_gate_rooted_at_checkout(af_bin, tmp_path: Path):
    """원장 #48·#56 — 유지(gate는 대상 checkout(커밋 sha의 clean checkout, 스택 root)을 cwd로 돌고 gate artifact에 로컬 절대 경로가 남지 않는다)."""
    probe = vh.gate_script("import os\nprint('CWD=' + os.getcwd())\njunit([('test_cwd', 'passed')])")
    gates = [vh.gate("cwd", ["python3", "probe.py"])]
    rp = sh.setup(af_bin, tmp_path, files={"svc/probe.py": probe, "probe.py": probe})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml(gates, judge_inputs=["**/probe.py"]))
    body, _ = sh.ok_start(rp, "--profile", "fixture:svc", "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"svc/a.txt": "a\n"})
    vh.cont(rp, body)
    assert _result(rp, body)["result"] == "green"
    rec = vh.receipt(rp, body)
    ran = vh.gate_of(rec, "cwd")
    assert ran["cwd"] == "svc"
    assert "CWD=svc" in ran["stdout"].splitlines()
    for path in (str(rp.leader), str(vh.ws(body)), str(rp.home)):
        assert path not in json.dumps(rec)


def test_profile_gate_resolves_to_installed_kit_path(af_bin, tmp_path: Path):
    """원장 #57 — 유지(gate 명령은 start가 pin한 profile(설치 managed `.agent-flow/profiles`·kit 카탈로그)에서 해석되고, 대상 checkout의 `scripts/`·checkout에 심은 profile·start 뒤 leader 편집에 의존하지 않는다)."""
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": FAIL},
                        judge_inputs=["gate.py"])
    # After start: the leader profile is edited and the checkout plants its own profile and scripts/.
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "pass.py"])]))
    vh.work(rp, body, {".agent-flow/profiles/fixture.yaml": vh.profile_yaml([vh.gate("x", ["python3", "pass.py"])]),
                       "scripts/gate": "#!/bin/sh\nexit 0\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert [(g["id"], g["argv"]) for g in rec["gates"]] == [("test", ["python3", "gate.py"])]
    assert _result(rp, body)["result"] == "fail"


def test_verify_results_with_different_fingerprints_are_not_combined(af_bin, tmp_path: Path):
    """원장 #66 — 유지(서로 다른 fingerprint의 gate 결과를 합쳐 full 통과로 보지 않는다 — receipt는 (sha, stack) 단위 하나의 전체 결과이고 다른 sha·다른 tree_hash·다른 스택의 green은 이 스택을 채우지 않는다)."""
    leader = ih.install_repo(af_bin, tmp_path / "leader")
    common = leader / ".git"
    stacks = [lf.stack("api", "api"), lf.stack("web", "web")]
    base = lf.base_run(stacks=stacks) + lf.to_verify(lf.SHA_B, ["api/x", "web/y"])

    def green(sha, stack, tree_hash=None):
        record = lf.evidence_verify(sha, tree_hash=tree_hash)
        record["payload"]["stack_id"] = stack
        return record

    cases = {
        "one_stack_only": [green(lf.SHA_B, "api")],
        "other_sha": [green(lf.SHA_C, "web"), green(lf.SHA_B, "api")],
        "other_tree_hash": [green(lf.SHA_B, "web", tree_hash=lf.SHA_A), green(lf.SHA_B, "api")],
    }
    for i, (name, extra) in enumerate(cases.items()):
        run = lf.run_id(60 + i)
        lf.write_run(common, run, base + extra)
        final = _replay_final(af_bin, leader, tmp_path, run)
        assert final == {"decision": "verify", "sha": lf.SHA_B, "stacks": ["web"]}, name
    run = lf.run_id(70)
    lf.write_run(common, run, base + [green(lf.SHA_B, "api"), green(lf.SHA_B, "web")])
    assert _replay_final(af_bin, leader, tmp_path, run)["decision"] != "verify"


def test_partial_gate_phase_never_routes_green(af_bin, tmp_path: Path):
    """원장 #138 — 유지(QA green은 `--phase all`로 돈 결과만 — 제어기 verify는 phase 필터 없이 pin된 gate 전부를 돌리고, 한 phase만 통과한 결과는 green이 아니다)."""
    gates = [vh.gate("lint", ["python3", "pass.py"], phase="pre-commit"),
             vh.gate("test", ["python3", "fail.py"], phase="pre-push"),
             vh.gate("smoke", ["python3", "pass.py"], phase="post-merge")]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"pass.py": PASS, "fail.py": FAIL},
                        judge_inputs=["pass.py", "fail.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert [(g["id"], g["phase"]) for g in rec["gates"]] == [
        ("lint", "pre-commit"), ("test", "pre-push"), ("smoke", "post-merge")]
    assert {g["id"]: g["outcome"] for g in rec["gates"]} == {"lint": "green", "test": "fail", "smoke": "green"}
    assert _result(rp, body)["result"] == "fail"


def test_gate_runtime_never_resolves_from_worker_copy_or_ancestor(af_bin, tmp_path: Path):
    """원장 #320 — 유지(gate runtime은 install pin(§13 (ii))이고 checkout에 심은 사본·조상 디렉터리·HOME·호출자 PATH의 같은 이름 실행 파일을 쓰지 않는다)."""
    planted = "#!/bin/sh\necho PLANTED-$0\nexit 0\n"
    gates = [vh.gate("rt", ["python3", "exe.py"])]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"exe.py": "import sys; print('EXE=' + sys.executable)\n"},
                        judge_inputs=["exe.py"])
    home_bin = rp.home / "bin"
    home_bin.mkdir()
    for directory in (home_bin, tmp_path):
        (directory / "python3").write_text(planted)
        (directory / "python3").chmod(0o755)
    copies = ("python3", "bin/python3", ".venv/bin/python3")
    for rel in copies:
        target = vh.ws(body) / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(planted)
        target.chmod(0o755)
    vh.work(rp, body, {rel: planted for rel in copies})
    vh.cont(rp, body, path=f"{home_bin}:{tmp_path}:/usr/bin:/bin")
    rec = vh.receipt(rp, body)
    out = vh.gate_of(rec, "rt")["stdout"]
    assert "PLANTED" not in out
    pinned = ih.kit_json(rp.leader)["toolchain"]["python"]["path"]
    assert f"EXE={pinned}" in out.splitlines()
    assert _result(rp, body)["result"] == "green"


def test_kit_gate_never_loads_code_from_the_checkout(af_bin, tmp_path: Path):
    """원장 #333 — 변경(packaging r1 P15: 1단계에 kit 소유 architecture-lint gate가 없다 → "kit gate는 checkout 코드를 로드하지 않음"은 static `af`로 충족 — checkout에 심은 `agent_flow` 패키지·`sitecustomize`·`.pth`는 제어기 verify 단계(checkout·판정)에서 실행되지 않는다)."""
    marker = Path("/dev/shm") / f"af-planted-{uuid.uuid4().hex}"
    hit = f"open({str(marker)!r}, 'a').write('loaded\\n')\n"
    rp, body = vh.setup(af_bin, tmp_path, [])
    vh.work(rp, body, {"agent_flow/__init__.py": hit, "agent_flow/__main__.py": hit, "sitecustomize.py": hit,
                       "usercustomize.py": hit, "planted.pth": "import os; " + hit.strip() + "\n",
                       "af_core.py": hit})
    try:
        vh.cont(rp, body)
        assert _result(rp, body)["result"] == "green"
        assert not marker.exists()
    finally:
        marker.unlink(missing_ok=True)


# --- the 1b stop-gate hook (design §32.x feat/1b-hooks-3; catalog C11; 원장 #228) ---------

import time  # noqa: E402

import conformance_ld as cl  # noqa: E402

D1 = {"id": "d1", "question": "may I edit legacy/frozen.py?", "options": ["yes", "no"], "blocking": True}


def _stop(rp: bh.Repo, ws: Path, session: str, *, active: bool | None = False, path: str = "/usr/bin:/bin",
          raw: bytes | None = None, timeout: int = 60) -> subprocess.CompletedProcess[str]:
    payload = {"session_id": session, "transcript_path": str(rp.tmp / "transcript.jsonl"), "cwd": str(ws),
               "permission_mode": "default", "hook_event_name": "Stop"}
    if active is not None:
        payload["stop_hook_active"] = active
    data = raw if raw is not None else json.dumps(payload).encode()
    result = subprocess.run([str(rp.binary), "hook", "stop-gate", "--host", "claude"], cwd=ws,
                            env=ih.env(rp.home, path=path), input=data, capture_output=True, timeout=timeout,
                            check=False)
    return subprocess.CompletedProcess(result.args, result.returncode, result.stdout.decode(), result.stderr.decode())


DIAGNOSTICS = "diagnostics"


def _state_root(rp: bh.Repo) -> dict:
    """The state root as the stop-gate leaves it, minus the §37.4 diagnostics store.

    The detached diagnostics writer (§37.4 (2)) may still be creating
    `diagnostics/.meta.json`, `.lock` and their tmp files after the hook has
    returned; that subtree is the one place a hook is allowed to write, and it
    is pruned before it is listed. Everything else must be unchanged.
    """
    return ih.tree_state(rp.common / "agent-flow", skip=(DIAGNOSTICS,))


def _answer(result: subprocess.CompletedProcess[str]) -> dict:
    """The stop-gate's one JSON line (exit 0, stderr empty)."""
    assert result.returncode == 0 and result.stderr == "", (result.returncode, result.stderr)
    [line] = result.stdout.splitlines()
    out = json.loads(line)
    assert set(out) in ({"decision", "reason"}, {"systemMessage"}), out
    return out


def _blocks(result) -> str:
    out = _answer(result)
    assert out.get("decision") == "block", out
    return out["reason"]


def _notes(result) -> str:
    out = _answer(result)
    assert "decision" not in out, out
    return out["systemMessage"]


def _silent(result) -> None:
    assert (result.returncode, result.stdout, result.stderr) == (0, "", ""), result


def _dir(path: Path) -> Path:
    path.mkdir(parents=True)
    return path


def _pending_verify(rp: bh.Repo) -> bh.Run:
    """A fixture run whose work exited into verify: the controller has a step pending."""
    run = bh.make_run(rp, 1, extra=lf.to_verify(lf.SHA_B, ["a.txt"]))
    bh.ok_bind(rp, run)
    return run


def _owned_work(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    owner = sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")
    assert owner.returncode == 0, owner.stderr
    return rp, body, run, ws


def _commit(rp: bh.Repo, ws: Path, name: str = "a.txt") -> str:
    (ws / name).write_text("x\n")
    rp.git("add", "-A", "-f", "--", name, cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", name, cwd=ws)
    return rp.git("rev-parse", "HEAD", cwd=ws)


def _handoff(rp: bh.Repo, run: str, ws: Path, **fields) -> None:
    doc = sh.handoff_doc(rp, run, ws, "the work", **fields)
    (ws / ".agent-flow-scratch").mkdir(exist_ok=True)
    (ws / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(doc))


def _ledger(rp: bh.Repo, run: str) -> bytes:
    return sh.ledger_path(rp, run).read_bytes()


def test_stop_gate_blocks_once_when_the_controller_has_a_pending_step(af_bin, tmp_path: Path):
    """원장 #228 — 유지(Stop hook은 ledger fact만 읽는다) — 설계 §32.x `feat/1b-hooks-3` 판정표·상한: owner 세션의 Stop에 제어기 단계(verify)가 남아 있으면 `{"decision": "block", "reason"}`로 한 번 막아 `af continue --worktree <ws>`를 시키고(§17 Stage C 하네스 정리의 제품판), 같은 연쇄의 다음 Stop(`stop_hook_active: true`)이나 그 필드가 없는 payload는 막지 않는다; 어느 경우에도 ledger·binding·spool에 쓰지 않는다(§37.4 진단 저장소 `agent-flow/diagnostics/**`만 예외 — 분리 진단 writer가 쓰는 유일한 곳)."""
    rp = bh.setup_repo(af_bin, tmp_path)
    run = _pending_verify(rp)
    ledger = bh.ledger_bytes(rp, run)
    state = _state_root(rp)
    scratch = ih.tree_state(run.path / ".agent-flow-scratch")
    reason = _blocks(_stop(rp, run.path, bh.SESSION))
    assert f"af continue --worktree {run.ws}" in reason and "verify" in reason
    for active in (True, None):
        note = _notes(_stop(rp, run.path, bh.SESSION, active=active))
        assert "not blocking again" in note and f"af continue --worktree {run.ws}" in note
    assert bh.ledger_bytes(rp, run) == ledger
    assert _state_root(rp) == state
    assert ih.tree_state(run.path / ".agent-flow-scratch") == scratch


def test_stop_gate_blocks_on_an_unreported_work_commit(af_bin, tmp_path: Path):
    """원장 #228 — 유지 / 설계 §22 불채택("Stop gate 1회 차단 + `.finished` 마커"; 상태 쓰기 없는 1회 상한은 유지) — 설계 §32.x `feat/1b-hooks-3` 2026-11-08 개정(#12 O-12, Stage 3 파일럿: on 6 run 중 4 run이 이 세션의 단계가 남은 render에서 알림만 받고 끝났다): work render에서 새 commit이 없어도 한 번 막아 할 일(commit·handoff·`af continue`)을 시키고, 같은 연쇄의 다음 Stop은 막지 않는다; int ws HEAD가 run이 기록한 tree와 다르면(보고되지 않은 commit) 그 commit을 이름으로 대며 한 번 막는다; 판단은 git 프로세스 없이 파일만 읽는다."""
    rp, body, run, ws = _owned_work(af_bin, tmp_path)
    reason = _blocks(_stop(rp, ws, "sess-owner"))
    assert f"af continue --worktree int-{run}" in reason and "commit" in reason
    assert "not blocking again" in _notes(_stop(rp, ws, "sess-owner", active=True))
    sha = _commit(rp, ws)
    reason = _blocks(_stop(rp, ws, "sess-owner"))
    assert sha[:12] in reason and f"af continue --worktree int-{run}" in reason
    assert "not blocking again" in _notes(_stop(rp, ws, "sess-owner", active=True))
    _handoff(rp, run, ws, open_decisions=[])
    sh.af(rp, "continue", "--run", run, cwd=ws)
    # The run has seen that commit now: the same stop no longer blocks on it.
    after = _stop(rp, ws, "sess-owner")
    assert after.returncode == 0 and (after.stdout == "" or "decision" not in json.loads(after.stdout))


def test_stop_gate_blocks_once_at_a_plan_render_of_its_own_session(af_bin, tmp_path: Path):
    """원장 #228 — 유지(1회 상한·쓰기 0) — 설계 §32.x `feat/1b-hooks-3` 2026-11-08 개정(#12 O-12, Stage 3 파일럿 P01·Stage 3b B001: 빌더가 plan을 내지 않고 끝냈다): 활성 노드가 이 세션의 plan이면 한 번 막아 `af plan submit <file>` 뒤 `af continue`를 시키고, 같은 연쇄의 다음 Stop(`stop_hook_active: true`)이나 그 필드가 없는 payload는 알림만 낸다; ledger는 바뀌지 않는다."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)  # spec → plan
    owner = sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")
    assert owner.returncode == 0, owner.stderr
    ledger = _ledger(rp, run)
    reason = _blocks(_stop(rp, ws, "sess-owner"))
    assert "af plan submit" in reason and f"af continue --worktree int-{run}" in reason
    for active in (True, None):
        assert "not blocking again" in _notes(_stop(rp, ws, "sess-owner", active=active))
    assert _ledger(rp, run) == ledger


def test_stop_gate_never_blocks_a_wait_on_the_user_or_the_handoff(af_bin, tmp_path: Path):
    """원장 #162 — 유지(hook은 사용자 결정을 대신하지 않는다) / #102 — 유지 — 설계 §32.x `feat/1b-hooks-3`·§35 4·5·R11: attestation 대기(`handoff_pending`)·사용자 결정 대기(`user_decision_pending`)·spec delta 대기(`spec_delta_pending`)에서는 세션을 막지 않고 `status.detail`과 같은 안내를 알림으로만 낸다 — 답·확정·handoff 기록 0, ledger 불변."""
    rp, body, run, ws = _owned_work(af_bin, tmp_path / "decision")
    _commit(rp, ws)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    ledger = _ledger(rp, run)
    note = _notes(_stop(rp, ws, "sess-owner"))
    assert "handoff" in note and "open_decisions" in note
    _handoff(rp, run, ws, open_decisions=[D1])
    waiting = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.status_json(waiting)["reason"] == "user_decision_pending"
    ledger = _ledger(rp, run)
    note = _notes(_stop(rp, ws, "sess-owner"))
    assert "may I edit legacy/frozen.py?" in note and "ask the user" in note
    assert _ledger(rp, run) == ledger
    assert not sh.of_type(rp, run, "approval.user_decision")

    rp2, body2, run2, ws2 = _owned_work(af_bin, tmp_path / "delta")
    (ws2 / sh.SPEC_PATH).write_text((ws2 / sh.SPEC_PATH).read_text() + "- S9: logs the flag (verify: test test_log)\n")
    pending = sh.af(rp2, "continue", "--worktree", f"int-{run2}", cwd=ws2)
    assert sh.report(pending)["observed"]["spec"] == "recorded"
    _commit(rp2, ws2)  # even with a commit the run cannot go forward before the user confirms
    ledger = _ledger(rp2, run2)
    note = _notes(_stop(rp2, ws2, "sess-owner"))
    assert "spec_delta_pending" in note and "spec delta pending" in note and "S9" in note
    assert _ledger(rp2, run2) == ledger and not sh.of_type(rp2, run2, "spec.delta_confirmed")


def test_stop_gate_is_silent_for_other_sessions_and_ended_runs(af_bin, tmp_path: Path):
    """원장 #232·#344 — 유지(owner가 아닌 세션에는 아무것도 없다; v1 `test_stop_hook_is_silent_without_session_participation`) — 설계 §32.x `feat/1b-hooks-3`: 다른 세션·unbound 세션·take-over된 옛 owner·끝난 run·JSON이 아닌 payload의 Stop은 출력 0·exit 0이다."""
    rp = bh.setup_repo(af_bin, _dir(tmp_path / "fixture"))
    run = _pending_verify(rp)
    _silent(_stop(rp, run.path, "sess-other"))
    for raw in (b"{oops", b"[]", b""):
        garbage = _stop(rp, run.path, bh.SESSION, raw=raw)
        assert (garbage.returncode, garbage.stdout) == (0, ""), raw
    unbound = bh.setup_repo(af_bin, _dir(tmp_path / "unbound"))
    lone = bh.make_run(unbound, 1, extra=lf.to_verify(lf.SHA_B, ["a.txt"]))
    _silent(_stop(unbound, lone.path, bh.SESSION))

    rp2, body, run2, ws = _owned_work(af_bin, tmp_path / "real")
    take = sh.af(rp2, "continue", "--worktree", f"int-{run2}", "--take-over", cwd=rp2.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    _commit(rp2, ws)
    _silent(_stop(rp2, ws, "sess-owner"))
    rp3, body3, run3, ws3 = _owned_work(af_bin, tmp_path / "aborted")
    assert sh.af(rp3, "abort", "--run", run3, cwd=rp3.leader).returncode == 0
    _silent(_stop(rp3, ws3, "sess-owner"))


def test_stop_gate_cap_records_blocked_without_eval_status(af_bin, tmp_path: Path):
    """원장 #228 — 유지 — 설계 §18.1 1b 이관 guard·§17(Stop hook은 `EVAL-STATUS`를 바꿀 수 없다)·§32.x `feat/1b-hooks-3` 상한: 상한에 닿은 Stop과 blocked run의 Stop은 막지 않고 run이 끝나지 않았다는 사실(사유·다음 명령)만 알리며, 어떤 출력도 `EVAL-STATUS`·완료(`done`) 주장을 담지 않는다."""
    rp = bh.setup_repo(af_bin, _dir(tmp_path / "cap"))
    run = _pending_verify(rp)
    for result in (_stop(rp, run.path, bh.SESSION), _stop(rp, run.path, bh.SESSION, active=True)):
        text = result.stdout
        assert "EVAL-STATUS" not in text and "done" not in text.lower().replace("not done", "")
    capped = _notes(_stop(rp, run.path, bh.SESSION, active=True))
    assert "is not finished" in capped
    blocked_repo = bh.setup_repo(af_bin, _dir(tmp_path / "blocked"))
    blocked = bh.make_run(blocked_repo, 1, extra=[*lf.to_verify(lf.SHA_B, ["a.txt"]),
                                                  lf.evidence_verify(lf.SHA_B, "unavailable")])
    bh.ok_bind(blocked_repo, blocked)
    replay = subprocess.run([str(af_bin), "replay", "--run", blocked.run], cwd=blocked_repo.leader,
                            capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "HOME": str(blocked_repo.home)})
    final = json.loads(replay.stdout.splitlines()[0])["final"]
    assert final["decision"] == "blocked", final
    note = _notes(_stop(blocked_repo, blocked.path, bh.SESSION))
    assert f"blocked ({final['reason']})" in note and "EVAL-STATUS" not in note


def test_stop_gate_respects_time_cap_and_discards_partial_output(af_bin, tmp_path: Path):
    """원장 #228 — 유지(Stop hook은 시간 상한 안에서 부분 출력을 버린다 — v1 `test_stop_guidance_times_out_and_kills_stalled_git_helper`·`…_discards_partial_worker_output`) — 설계 §32.x `feat/1b-hooks-3`: stop-gate는 프로세스를 띄우지 않으므로 PATH의 멈춘 `git`과 무관하게 끝나고, 출력은 판정 뒤 한 번에 쓰는 JSON 한 줄이며, 상태 루트·ws spool에 쓰지 않는다(§37.4 진단 저장소 `agent-flow/diagnostics/**` 제외)."""
    rp = bh.setup_repo(af_bin, tmp_path)
    run = _pending_verify(rp)
    fake = tmp_path / "bin"
    fake.mkdir()
    marker = tmp_path / "git-ran"
    (fake / "git").write_text(f"#!/bin/sh\ntouch {marker}\nexec sleep 600\n")
    (fake / "git").chmod(0o755)
    state = _state_root(rp)
    started = time.monotonic()
    result = _stop(rp, run.path, bh.SESSION, path=f"{fake}:/usr/bin:/bin", timeout=20)
    assert time.monotonic() - started < 8
    assert not marker.exists()
    assert result.stdout.count("\n") == 1
    _blocks(result)
    assert _state_root(rp) == state
    huge = b'{"hook_event_name": "Stop", "session_id": "' + b"x" * (9 * 1024 * 1024) + b'"}'
    _silent_or_note = _stop(rp, run.path, bh.SESSION, raw=huge)
    assert _silent_or_note.returncode == 0 and _silent_or_note.stdout == ""


def test_the_stop_gate_snapshot_prunes_only_the_diagnostics_store(af_bin, tmp_path: Path):
    """원장 #228 — 유지(훅은 진단 저장소 밖 상태 루트에 쓰지 않는다) — 설계 §37.4 (2): 분리 진단 writer가 쓰는 `agent-flow/diagnostics/**`만 스냅숏에서 빠지고, 그 밖의 어떤 쓰기(파일·디렉터리·내용 변경)도 스냅숏을 바꾼다."""
    rp = bh.setup_repo(af_bin, tmp_path)
    root = rp.common / "agent-flow"
    before = _state_root(rp)
    store = root / DIAGNOSTICS
    store.mkdir(exist_ok=True)
    (store / ".meta.json").write_text("{}")
    (store / "..meta.json.tmp.1").write_text("{}")
    assert _state_root(rp) == before
    (store / "..meta.json.tmp.1").unlink()
    assert _state_root(rp) == before
    for stray in (root / "runs-stray", root / "diagnostics-other"):
        stray.write_text("x")
        assert _state_root(rp) != before, stray
        stray.unlink()
    (root / "stray-dir").mkdir()
    assert _state_root(rp) != before


def test_codex_stop_gate_uses_the_json_channel(af_bin, tmp_path: Path):
    """원장 #471 — 유지(Codex·OMP·Pi는 도구 뒤에 exit 2를 내지 않는다 — Stop도 같은 JSON 채널) — 설계 §32.x `feat/1b-hooks-3`(실측 Codex 0.165.0: Stop `{"decision": "block", "reason"}`은 reason을 user 메시지로 넣어 턴을 잇고, 다음 Stop은 `stop_hook_active: true`): 캡처한 Codex Stop payload의 owner 세션은 막기 JSON·exit 0, 다른 세션은 0."""
    repo, run = cl.setup(af_bin, tmp_path, "codex")
    bh.append(repo, run, *lf.to_verify(lf.SHA_B, ["a.txt"]))
    cl.bind_as(repo, run, "codex")
    ctx = cl.context(repo, run)
    owner = cl.payload("codex/stop.json", {**ctx, "CWD": str(run.path)})
    result = cl.run_hook(repo, "stop-gate", "codex", owner, run.path)
    assert result.returncode == 0 and result.stderr == ""
    out = json.loads(result.stdout)
    assert out["decision"] == "block" and f"af continue --worktree {run.ws}" in out["reason"]
    again = cl.run_hook(repo, "stop-gate", "codex", {**owner, "stop_hook_active": True}, run.path)
    assert "decision" not in json.loads(again.stdout) and again.returncode == 0
    other = cl.run_hook(repo, "stop-gate", "codex", {**owner, "session_id": "sess-other"}, run.path)
    assert (other.returncode, other.stdout) == (0, "")
