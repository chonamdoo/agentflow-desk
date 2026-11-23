"""Multi-stack verify (design §32.x `feat/1b-stack-verify`, R15 K-P3·K-P4·K-P9, §9 영향 스택).

A run may pin several stacks (team ``stacks[]`` or several exact detection
candidates). ``continue`` verifies every affected stack of the target sha:
each stack's gates run with the stack ``root`` as cwd, stacks that share a
``provision_root`` are provisioned once in one checkout (each with its own
HOME, JUnit path and gate caches), one stack's ``fail`` does not stop the
others, and spec ``test`` criteria are judged on the union of the affected
stacks' receipts. ``start`` refuses what one run cannot hold: stacks whose
run-level sections (``branching``·``pr``·``execution``) disagree, and a JVM
build-tool conflict in a stack root without local gates.

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import shutil
import subprocess
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh

PYPROJECT = "[project]\nname = \"fixture\"\nversion = \"0\"\nrequires-python = \">=3.8\"\ndependencies = []\n"

# A gate (run as `python3 gate.py` from the stack root): where it runs and in which environment.
WHERE = vh.gate_script("""
import os, sys
print('CWD=' + os.path.basename(os.getcwd()))
print('VENV=' + str(sys.prefix.endswith('.venv')))
""")


def _profile(pid: str, gates: list[dict], *, base: str = "main", provision: list[str] | None = None) -> str:
    text = vh.profile_yaml(gates, pid=pid, provision=provision, judge_inputs=["**/*.py", "README.md"])
    return text if base == "main" else text.replace("  base: main", f"  base: {base}", 1)


def _multi(af_bin: Path, tmp_path: Path, stacks: str, profiles: dict[str, str], *,
           files: dict[str, str] | None = None, install_args: tuple[str, ...] = (), lock: bool = False,
           spec: str | None = None, plan: dict | None = None):
    """An installed leader with ``files``, the profiles, a team ``stacks[]`` declaration and a run at work."""
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args)
    if lock:
        (rp.leader / "uv.lock").unlink()  # the fixture placeholder; lock for real
        env = {"PATH": "/usr/bin:/bin", "HOME": str(rp.home), "UV_PYTHON": "/usr/bin/python3",
               "UV_PYTHON_DOWNLOADS": "never", "UV_NO_CONFIG": "1", "UV_CACHE_DIR": str(rp.tmp / "uv-cache")}
        subprocess.run([vh.uv_path(), "lock", "--offline"], cwd=rp.leader, env=env, check=True,
                       capture_output=True, text=True)
        sh.commit_all(rp, "lock")
    for pid, text in profiles.items():
        sh.write(rp.leader / ".agent-flow" / "profiles" / f"{pid}.yaml", text)
    sh.team(rp, "schema: 1\nstacks:\n" + stacks)
    spec_path = sh.spec_file(rp) if spec is None else sh.write(rp.tmp / "spec.md", spec)
    body, _ = sh.ok_start(rp, "--spec", str(spec_path))
    if plan is None:
        sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    else:
        sh.to_work(rp, body["run"], plan)
    return rp, body


def _by_stack(rp, body) -> dict[str, list[dict]]:
    out: dict[str, list[dict]] = {}
    for r in vh.results(rp, body):
        out.setdefault(r["payload"]["stack_id"], []).append(r)
    return out


def _counting_uv(tmp_path: Path) -> Path:
    """A uv pin that counts its `sync` calls in the run's uv cache (the one directory both it and the test see)."""
    bindir = tmp_path / "uvbin"
    bindir.mkdir()
    shutil.copy2(vh.uv_path(), bindir / "uv-real")
    wrapper = bindir / "uv"
    wrapper.write_text('#!/bin/sh\nif [ "$1" = sync ] && [ -n "$UV_CACHE_DIR" ]; then\n'
                       '  echo sync >> "$UV_CACHE_DIR/af-test-sync-calls"\nfi\n'
                       'exec "$(dirname "$0")/uv-real" "$@"\n')
    wrapper.chmod(0o755)
    return wrapper


def test_verify_runs_each_affected_stack_in_its_root_and_provisions_from_its_provision_root(af_bin, tmp_path: Path):
    """원장 #286 — 변경(R15 r1: provisioning은 스택 `provision_root`의 lock@sha, gate cwd는 스택 root — 1b 다중 실행) / 원장 #320 — 유지(한 번 결정한 runtime을 같은 대상 안에서 공유) / 설계 §32.x `feat/1b-stack-verify`: 같은 `provision_root`(`.`)를 가진 두 스택은 한 checkout에서 `uv sync` 1회로 provisioning되고, 각 스택의 gate는 자기 root에서 그 venv로 돈다; 결과·receipt는 스택마다(`stack_id`·`root`·`provision_root`·`provisioning.shared_with`)."""
    uv = _counting_uv(tmp_path)
    gates = [vh.gate("where", ["python", "gate.py"])]
    stacks = ("  - {id: api, profile: fa, root: svc/api, provision_root: .}\n"
              "  - {id: web, profile: fb, root: svc/web, provision_root: .}\n")
    rp, body = _multi(af_bin, tmp_path, stacks, {"fa": _profile("fa", gates), "fb": _profile("fb", gates)},
                      files={"pyproject.toml": PYPROJECT, "svc/api/gate.py": WHERE, "svc/web/gate.py": WHERE},
                      install_args=("--toolchain", f"uv={uv}"), lock=True)
    pinned = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert [(s["id"], s["root"], s["provision_root"]) for s in pinned] == [("api", "svc/api", "."),
                                                                          ("web", "svc/web", ".")]
    vh.work(rp, body, {"svc/api/a.py": "a = 1\n"})
    vh.cont(rp, body)
    done = _by_stack(rp, body)
    assert sorted(done) == ["api", "web"], [r["payload"] for r in vh.results(rp, body)]
    for sid, root, other in (("api", "svc/api", "web"), ("web", "svc/web", "api")):
        [rec_ref] = done[sid]
        assert rec_ref["payload"]["result"] == "green", vh.receipt(rp, body, rec_ref["seq"])
        rec = vh.receipt(rp, body, rec_ref["seq"])
        assert (rec["stack_id"], rec["root"], rec["provision_root"]) == (sid, root, ".")
        assert rec["provisioning"]["kind"] == "uv_lock" and rec["provisioning"]["result"] == "ok"
        assert rec["provisioning"]["shared_with"] == [other]
        gate = vh.gate_of(rec, "where")
        assert gate["cwd"] == root
        assert f"CWD={root.rsplit('/', 1)[1]}" in gate["stdout"].splitlines()
        assert "VENV=True" in gate["stdout"].splitlines()
    calls = rp.common / "agent-flow" / "cache" / body["run"] / "uv" / "af-test-sync-calls"
    assert calls.read_text().split() == ["sync"]


def test_a_failing_stack_does_not_stop_the_other_stacks(af_bin, tmp_path: Path):
    """원장 #138 — 유지(R15 r1: 다중 스택에서도 일부 스택의 결과는 green이 아니다) / 설계 §32.x `feat/1b-stack-verify`: 한 스택의 `fail`은 다른 스택의 verify를 멈추지 않는다 — 두 스택 모두 결과를 갖고(실패 스택만 `rerun_on_fail` 재실행), run은 `fail` key로 라우팅된다(green 아님)."""
    fail = vh.gate_script("junit([('test_a', 'failed')])\nraise SystemExit(1)")
    ok = vh.gate_script("junit([('test_b', 'passed')])")
    gates = [vh.gate("test", ["python3", "gate.py"])]
    stacks = "  - {id: a, profile: fa, root: a}\n  - {id: b, profile: fb, root: b}\n"
    rp, body = _multi(af_bin, tmp_path, stacks, {"fa": _profile("fa", gates), "fb": _profile("fb", gates)},
                      files={"a/gate.py": fail, "b/gate.py": ok})
    vh.work(rp, body, {"a/x.txt": "x\n"})
    first = vh.cont(rp, body)
    done = _by_stack(rp, body)
    assert [r["payload"]["result"] for r in done["a"]] == ["fail", "fail"]  # the first fail and its re-run
    assert [r["payload"]["result"] for r in done["b"]] == ["green"]
    assert vh.decision(first) != {"decision": "review"}
    assert not any(r["type"] == "edge.taken" and r["payload"].get("key") == "green"
                   for r in vh.records(rp, body))


def test_stacks_sharing_a_checkout_get_their_own_home_and_gate_caches(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-verify` 스택 격리: 같은 `provision_root` 묶음은 checkout 하나를 쓰지만 gate의 HOME·TMPDIR·JUnit 경로는 스택마다 다르다 — 앞 스택 gate가 HOME에 남긴 파일은 다음 스택 gate의 입력이 아니다."""
    plant = vh.gate_script("""
import os, pathlib
pathlib.Path(os.environ['HOME'], 'planted.txt').write_text('from a')
pathlib.Path(os.environ['TMPDIR'], 'planted.txt').write_text('from a')
junit([('test_a', 'passed')])
""")
    look = vh.gate_script("""
import os, pathlib
seen = [p for p in (pathlib.Path(os.environ['HOME'], 'planted.txt'), pathlib.Path(os.environ['TMPDIR'], 'planted.txt'))
        if p.exists()]
print('SEEN=' + str(len(seen)))
junit([('test_b', 'passed' if not seen else 'failed')])
raise SystemExit(1 if seen else 0)
""")
    gates = [vh.gate("test", ["python3", "gate.py"])]
    stacks = ("  - {id: a, profile: fa, root: a, provision_root: .}\n"
              "  - {id: b, profile: fb, root: b, provision_root: .}\n")
    rp, body = _multi(af_bin, tmp_path, stacks, {"fa": _profile("fa", gates), "fb": _profile("fb", gates)},
                      files={"a/gate.py": plant, "b/gate.py": look})
    vh.work(rp, body, {"a/x.txt": "x\n"})
    vh.cont(rp, body)
    done = _by_stack(rp, body)
    assert [r["payload"]["result"] for r in done["a"]] == ["green"]
    assert [r["payload"]["result"] for r in done["b"]] == ["green"], vh.receipt(rp, body, done["b"][-1]["seq"])
    rec_b = vh.receipt(rp, body, done["b"][-1]["seq"])
    assert rec_b["provisioning"]["shared_with"] == ["a"]
    assert "SEEN=0" in vh.gate_of(rec_b, "test")["stdout"].splitlines()


def test_a_stack_that_changes_the_checkout_is_invalid_alone(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 (3) bracket·§32.x `feat/1b-stack-verify`: 같은 checkout 묶음에서 한 스택의 gate가 checkout을 바꾸면 그 스택만 `invalid(checkout_changed)`이고, 남은 스택은 새로 추출·provisioning한 checkout에서 판정된다(`green`)."""
    dirty = vh.gate_script("open('out.txt', 'w').write('x')\njunit([('test_a', 'passed')])")
    ok = vh.gate_script("""
import os
print('CLEAN=' + str(not os.path.exists('../a/out.txt')))
junit([('test_b', 'passed' if not os.path.exists('../a/out.txt') else 'failed')])
raise SystemExit(0 if not os.path.exists('../a/out.txt') else 1)
""")
    gates = [vh.gate("test", ["python3", "gate.py"])]
    stacks = ("  - {id: a, profile: fa, root: a, provision_root: .}\n"
              "  - {id: b, profile: fb, root: b, provision_root: .}\n")
    rp, body = _multi(af_bin, tmp_path, stacks, {"fa": _profile("fa", gates), "fb": _profile("fb", gates)},
                      files={"a/gate.py": dirty, "b/gate.py": ok})
    vh.work(rp, body, {"a/x.txt": "x\n"})
    vh.cont(rp, body)
    done = _by_stack(rp, body)
    assert [(r["payload"]["result"], r["payload"]["reason"]) for r in done["a"]] == [("invalid", "checkout_changed")]
    assert [r["payload"]["result"] for r in done["b"]] == ["green"], vh.receipt(rp, body, done["b"][-1]["seq"])
    assert vh.receipt(rp, body, done["b"][-1]["seq"])["provisioning"]["shared_with"] == []


def test_test_criteria_are_judged_on_the_union_of_every_affected_stack(af_bin, tmp_path: Path):
    """원장 #118 — 유지(`kind=test`는 제어기 재실행 JUnit에서 같은 이름의 테스트가 통과했을 때만 met) / 설계 §32.x `feat/1b-stack-verify` spec 판정: 다중 스택에서는 영향 스택 전부가 `green|fail`이 된 뒤 그 receipt들의 testcase 합집합으로 한 번 판정한다 — 다른 스택에 있는 테스트를 첫 스택의 receipt만 보고 unmet으로 기록하지 않는다."""
    gate_a = vh.gate_script("junit([('test_in_a', 'passed')])")
    gate_b = vh.gate_script("junit([('test_in_b', 'passed')])")
    gates = [vh.gate("test", ["python3", "gate.py"])]
    stacks = "  - {id: a, profile: fa, root: a}\n  - {id: b, profile: fb, root: b}\n"
    spec = ("# SPEC\n\n- S1: b works (verify: test test_in_b)\n- S2: a works (verify: test test_in_a)\n"
            "- S3: nowhere (verify: test test_missing)\n")
    rp, body = _multi(af_bin, tmp_path, stacks, {"fa": _profile("fa", gates), "fb": _profile("fb", gates)},
                      files={"a/gate.py": gate_a, "b/gate.py": gate_b}, spec=spec,
                      plan=sh.plan_body(("S1", "S2", "S3")))
    head = vh.work(rp, body, {".agent-flow/spec.md": spec, "a/x.txt": "x\n"})
    vh.cont(rp, body)
    specs = [r["payload"] for r in vh.of_type(rp, body, "evidence.spec")]
    met = {(s["spec_id"], s["sha"]): s["met"] for s in specs}
    assert met == {("S1", head): True, ("S2", head): True, ("S3", head): False}, specs
    assert len(specs) == 3


def test_build_tool_conflict_in_a_root_requires_local_gates(af_bin, tmp_path: Path):
    """원장 해당 없음(v1 `test_server_build_tool_and_local_gate_precedence` 이관, #286 계보) — 설계 §32.x `feat/1b-stack-verify`(R15 K-P3): 스택 root에 Maven(`pom.xml`)과 Gradle(`build.gradle.kts`) 표지가 함께 있고 그 스택의 gate가 JVM build tool을 부르면, override가 `gates`를 선언하지 않는 한 `start`는 rc 2 `build_tool_conflict`(잔류 0); `@<stack>.local.yaml`의 gate 선언이 우선해 통과하고, JVM build tool을 부르지 않는 스택은 표지가 있어도 판정 밖이다."""
    files = {"svc/pom.xml": "<project/>\n", "svc/build.gradle.kts": "plugins { java }\n", "svc/gradlew": "#!/bin/sh\n",
             "svc/checks": "#!/bin/sh\nexit 0\n"}
    rp = sh.setup(af_bin, tmp_path / "conflict", files=files)
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: spring, root: svc}\n")
    before = sh.residue(rp)
    refused = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "build_tool_conflict", refused
    assert "pom.xml" in refused["message"] and "build.gradle.kts" in refused["message"]
    assert "gates" in refused["message"]
    assert sh.residue(rp) == before
    sh.write(rp.leader / ".agent-flow" / "profiles" / "spring@svc.local.yaml",
             "gates:\n  - id: test\n    command: [./checks, server]\n    required: true\njudge_inputs: [svc/checks]\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    [stack] = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert (stack["id"], stack["profile"], stack["local_override_digest"] is not None) == ("svc", "spring", True)

    # A stack whose gates call no JVM build tool is not judged on the markers in its root.
    py = sh.setup(af_bin, tmp_path / "python", files={"pyproject.toml": "[project]\nname = \"x\"\n",
                                                      "pom.xml": "<project/>\n", "build.gradle": "\n"})
    sh.team(py, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n")
    sh.ok_start(py, "--spec", str(sh.spec_file(py)))


def test_stack_check_previews_the_build_tool_conflict_start_refuses(af_bin, tmp_path: Path):
    """원장 해당 없음(v1 `test_server_build_tool_and_local_gate_precedence` 계보) — 설계 §32.x `feat/1b-stack-apply`(`build_tool_conflict`의 위치): 판정 함수는 하나 — `start`는 base commit의 tree, `af stack check`(따라서 `doctor`의 `stack.declaration`)는 leader `HEAD`의 tree에서 같은 규칙으로 판정한다(커밋되지 않은 표지는 미리보기 밖); override `gates`가 있으면 둘 다 통과한다."""
    files = {"svc/pom.xml": "<project/>\n", "svc/build.gradle.kts": "plugins { java }\n", "svc/gradlew": "#!/bin/sh\n",
             "svc/checks": "#!/bin/sh\nexit 0\n"}
    rp = sh.setup(af_bin, tmp_path / "conflict", files=files)
    sh.team(rp, "schema: 1\nstacks:\n  - {id: svc, profile: spring, root: svc}\n")
    check = sh.af(rp, "stack", "check")
    assert check.returncode == 2, check.stdout + check.stderr
    body = json.loads(check.stdout)
    [error] = [e for e in body["errors"] if e["code"] == "build_tool_conflict"]
    assert "pom.xml" in error["message"] and "build.gradle.kts" in error["message"]
    doctor = sh.af(rp, "doctor")
    rows = [c for c in json.loads(doctor.stdout)["doctor"]["checks"] if c["id"] == "stack.declaration"]
    assert [(c["subject"], c["severity"], c["fix"]) for c in rows] == [("build_tool_conflict", "warning", "af stack check")]
    sh.write(rp.leader / ".agent-flow" / "profiles" / "spring@svc.local.yaml",
             "gates:\n  - id: test\n    command: [./checks, server]\n    required: true\njudge_inputs: [svc/checks]\n")
    check = sh.af(rp, "stack", "check")
    assert check.returncode == 0, check.stdout + check.stderr

    # Markers only in the work tree are not in HEAD's tree: no preview refusal (start judges its base).
    loose = sh.setup(af_bin, tmp_path / "loose", files={"svc/pom.xml": "<project/>\n", "svc/gradlew": "#!/bin/sh\n"})
    sh.team(loose, "schema: 1\nstacks:\n  - {id: svc, profile: spring, root: svc}\n")
    sh.write(loose.leader / "svc" / "build.gradle", "\n")
    check = sh.af(loose, "stack", "check")
    assert "build_tool_conflict" not in check.stdout, check.stdout


def test_stacks_that_disagree_on_run_sections_are_refused(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-verify` "아직 거부하는 것": run은 base·target·reviewer 규칙을 하나만 가지므로 스택마다 resolve된 `branching`·`pr`·`execution`이 다르면 `start` rc 2 `stack_conflict`(섹션·스택 id 명시, 잔류 0); 같으면 pin한다."""
    gates = [vh.gate("test", ["python3", "pass.py"])]
    rp = sh.setup(af_bin, tmp_path, files={"a/README": "a\n", "b/README": "b\n",
                                           "a/pass.py": "pass\n", "b/pass.py": "pass\n"})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fa.yaml", _profile("fa", gates))
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fb.yaml", _profile("fb", gates, base="develop"))
    sh.team(rp, "schema: 1\nstacks:\n  - {id: a, profile: fa, root: a}\n  - {id: b, profile: fb, root: b}\n")
    before = sh.residue(rp)
    refused = sh.refused(sh.start(rp, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "stack_conflict", refused
    assert "branching" in refused["message"] and "a" in refused["message"] and "b" in refused["message"]
    assert sh.residue(rp) == before
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fb.yaml", _profile("fb", gates))
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    assert [s["id"] for s in sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]] == ["a", "b"]


def _fake_tool(root: Path, name: str, real: str | None, version: str) -> Path:
    """A toolchain pin that, like a real interpreter, reads its library first and dies when it cannot
    (the library lives next to, not inside, the pinned binary's directory: outside the verify read set)."""
    lib = root / "lib"
    lib.mkdir(parents=True)
    (lib / "marker").write_text("stdlib\n")
    bindir = root / "bin"
    bindir.mkdir()
    tool = bindir / name
    run = f'exec {real} "$@"' if real else "exit 0"
    tool.write_text(f'#!/bin/sh\n[ "$1" = --version ] && {{ echo "{version}"; exit 0; }}\n'
                    f'cat "$(dirname "$0")/../lib/marker" > /dev/null 2>&1 || '
                    f'{{ echo "Fatal error: cannot read the library" >&2; exit 1; }}\n{run}\n')
    tool.chmod(0o755)
    return tool


def test_a_host_toolchain_that_cannot_start_under_the_verify_profile_is_unavailable_not_fail(af_bin, tmp_path: Path):
    """원장 #382 — 유지(시작할 수 없는 필수 gate는 `fail`이 아니라 `unavailable` → `blocked`, 비소비) / 설계 §32.x `feat/1b-stack-verify` 다른 toolchain probe: gate가 쓰는 host toolchain pin(python·node)을 gate 전에 같은 verify profile에서 1회 돌려(`python -I -c pass`·`node -e 0`) 실패하면 gate는 실행되지 않고 전부 `unavailable(toolchain_unreadable)` → `blocked(gate_unavailable)`; receipt `toolchain_probes[]`."""
    cases = {
        "python": (["python3", "gate.py"], "python", "/usr/bin/python3", "Python 3.12.0",
                   ["python", "-I", "-c", "pass"]),
        "node": (["node", "gate.js"], "node", None, "v22.0.0", ["node", "-e", "0"]),
    }
    for case, (argv, pin, real, version, probe_argv) in cases.items():
        tool = _fake_tool(tmp_path / case / "tool", pin, real, version)
        gate = vh.gate_script("junit([('test_ok', 'passed')])")
        rp, body = vh.setup(af_bin, tmp_path / case / "run", [vh.gate("test", argv)],
                            files={"gate.py": gate, "gate.js": "process.exit(0)\n"},
                            install_args=("--toolchain", f"{pin}={tool}"),
                            judge_inputs=["gate.js"] if case == "node" else ["gate.py"])
        vh.work(rp, body, {"a.txt": "a\n"})
        result = vh.cont(rp, body)
        assert vh.decision(result) == {"decision": "blocked", "reason": "gate_unavailable"}, (case, result.stdout)
        rec = vh.receipt(rp, body)
        g = vh.gate_of(rec, "test")
        assert (g["outcome"], g["reason"]) == ("unavailable", "toolchain_unreadable"), (case, rec)
        assert g["exit_code"] is None
        [probe] = [p for p in rec["toolchain_probes"] if p["tool"] == pin]
        assert probe["argv"] == probe_argv and probe["result"] == "failed" and probe["exit_code"] == 1, probe
        assert vh.consuming(rp, body) == []
        # Environment action: the library becomes readable inside the verify set; the run resumes.
        lib = tool.parent.parent / "lib"
        shutil.rmtree(lib)
        (tool.parent / "lib").mkdir()
        (tool.parent / "lib" / "marker").write_text("stdlib\n")
        tool.write_text(tool.read_text().replace("/../lib/marker", "/lib/marker"))
        if case == "node":
            break  # the fake node cannot run a real script; the probe path is what this case pins
        vh.cont(rp, body)
        rec = vh.receipt(rp, body)
        assert vh.results(rp, body)[-1]["payload"]["result"] == "green", rec
        assert [p["result"] for p in rec["toolchain_probes"] if p["tool"] == pin] == ["ok"]
        assert vh.consuming(rp, body) == []


def test_single_stack_receipt_keeps_its_shape_with_the_new_fields(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-verify` receipt: 단일 스택에서도 receipt는 `provision_root`·`provisioning.shared_with: []`·`toolchain_probes[]`를 갖고, 나머지 필드는 1a 그대로다."""
    gate = vh.gate_script("junit([('test_ok', 'passed')])")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": gate},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green", rec
    assert (rec["stack_id"], rec["root"], rec["provision_root"]) == ("default", ".", ".")
    assert rec["provisioning"]["shared_with"] == []
    assert [p["tool"] for p in rec["toolchain_probes"]] == ["python"]
    assert json.dumps(rec["toolchain_probes"][0]["argv"]) == json.dumps(["python", "-I", "-c", "pass"])
