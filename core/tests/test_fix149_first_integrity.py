"""Guards for U16 (가) atomic reservation integrity batch, F9 `[integrity]` batch, and F5 strict pin resolution."""

from __future__ import annotations

import json
import os
import threading
import time
from pathlib import Path

import pytest

import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh


@pytest.fixture(scope="session")
def af_seam_bin() -> Path:
    configured = os.environ.get("AF_SEAM_BIN", "")
    assert configured, (
        "AF_SEAM_BIN is required for AF_TEST_VERIFY_* tests: "
        "build with `--features af-cli/test-seams` and set AF_SEAM_BIN"
    )
    path = Path(configured)
    assert path.is_absolute() and path.is_file() and os.access(path, os.X_OK), (
        f"AF_SEAM_BIN must be an executable absolute path: {configured!r}"
    )
    return path


def _setup_single(
    af_bin: Path,
    tmp_path: Path,
    *,
    extra_files: dict[str, str] | None = None,
    spec_text: str = rh.SPEC,
):
    paths = rh.write_fixture(tmp_path)
    spec_path = sh.write(tmp_path / "spec.md", spec_text)
    rp, body = vh.setup(
        af_bin,
        tmp_path,
        [vh.gate("test", ["python3", "gate.py"])],
        files={"gate.py": rh.PASS_GATE, **(extra_files or {})},
        start_args=("--spec", str(spec_path)),
        install_args=rh.install_args(paths),
        judge_inputs=["gate.py"],
    )
    rh.config(tmp_path, {})
    return rp, body


def test_1_to_7_and_12_reservation_batch_order_probes_reverify_and_task(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (1)·(2)·(3)·(4)·(5)·(6)·(7)·(12): verify 예약은 `[integrity, incomplete...]`를 원자 batch로 쓰고 kill 전엔 0건이며 probe·지연 RED·task는 integrity를 쓰지 않고 review 재검증은 새 SHA마다 integrity를 쓴다."""
    rp, body = _setup_single(af_bin, tmp_path / "atomic")
    rh.config(tmp_path / "atomic", {"*": {"stdout": "## Review\nNeeds changes.\n\nverdict: request-changes\n"}})
    head = vh.work(rp, body, {"flag.txt": "x\n", "a.txt": "1\n"})
    expected_tree = rp.git("rev-parse", f"{head}^{{tree}}", cwd=vh.ws(body)).strip()

    killed = vh.cont(rp, body, extra_env={"AF_TEST_KILL_BEFORE": "evidence.integrity"})
    assert killed.returncode == -9
    assert not vh.of_type(rp, body, "evidence.integrity")
    assert not [r for r in vh.of_type(rp, body, "evidence.verify") if r["payload"]["sha"] == head]

    vh.cont(rp, body)
    records = vh.records(rp, body)
    int_idx = next(i for i, r in enumerate(records) if r["type"] == "evidence.integrity" and r["payload"]["sha"] == head)
    inc_idx = next(i for i, r in enumerate(records) if r["type"] == "evidence.verify" and r["payload"]["result"] == "incomplete" and r["payload"]["sha"] == head)
    assert int_idx + 1 == inc_idx
    assert records[int_idx]["payload"]["tree_hash"] == expected_tree
    final_idx = next(i for i, r in enumerate(records) if r["type"] == "evidence.verify" and r["payload"]["result"] == "green" and r["payload"]["sha"] == head)
    assert not any(r["type"] == "evidence.integrity" for r in records[final_idx:])

    head2 = vh.work(rp, body, {"a.txt": "2\n"}, message="rework commit")
    vh.cont(rp, body)
    assert len([r for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head2]) == 1

    rp_probe = sh.setup(
        af_bin,
        tmp_path / "probe",
        files={
            "gate.py": vh.gate_script(
                "import pathlib\n"
                "cases = [('test_other', 'passed')]\n"
                "ok = True\n"
                "if pathlib.Path('tests/test_repro.py').exists():\n"
                "    ok = pathlib.Path('ok.txt').exists()\n"
                "    cases.append(('test_flag', 'passed' if ok else 'failed'))\n"
                "junit(cases)\n"
                "raise SystemExit(0 if ok else 1)\n"
            )
        },
    )
    sh.write(
        rp_probe.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]),
    )
    b_probe, _ = sh.ok_start(
        rp_probe,
        "--profile",
        vh.PROFILE,
        "--spec",
        str(sh.spec_file(rp_probe, rh.SPEC)),
        composition="bugfix@1",
    )
    bugfix_plan = sh.plan_body()
    bugfix_plan["tasks"][0]["test_first"] = {"kind": "new", "test_ids": ["test_flag"]}
    sh.to_work(rp_probe, b_probe["run"], bugfix_plan, ws=sh.ws_of(b_probe))
    sha_a = vh.work(rp_probe, b_probe, {"tests/test_repro.py": "pass\n"})
    sh.cont(rp_probe, b_probe["run"])
    assert not sh.of_type(rp_probe, b_probe["run"], "evidence.integrity")
    assert sh.of_type(rp_probe, b_probe["run"], "evidence.verify")

    sha_b = vh.work(rp_probe, b_probe, {"ok.txt": "1\n"}, message="fix for verify")
    vh.cont(rp_probe, b_probe)
    ints = [r["payload"]["sha"] for r in sh.of_type(rp_probe, b_probe["run"], "evidence.integrity")]
    assert sha_a not in ints and sha_b in ints, ints


def test_8_and_8_prime_five_stacks_and_multi_groups_preserve_single_integrity(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (8)·(8′): 5개 stack 한 run(전용 batch 상한 `1+5=6`)과 다중 provision group에서 integrity는 1건이고 모든 stack의 incomplete가 뒤따른다."""
    files = {f"s{i}/gate.py": "pass\n" for i in range(5)}
    rp = sh.setup(af_bin, tmp_path, files=files)
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "f.yaml",
        vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], pid="f", judge_inputs=["**/gate.py"]),
    )
    stacks_yaml = "\n".join(f"  - {{id: s{i}, profile: f, root: s{i}, provision_root: g{i % 2}}}" for i in range(5))
    for g in ("g0", "g1"):
        (rp.leader / g).mkdir(exist_ok=True)
        (rp.leader / g / ".keep").write_text("", encoding="utf-8")
    sh.commit_all(rp, "groups")
    sh.team(rp, "schema: 1\nstacks:\n" + stacks_yaml + "\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run = body["run"]
    sh.to_work(rp, run, ws=sh.ws_of(body))
    head = vh.work(rp, body, {"s0/a.txt": "2\n"})
    vh.cont(rp, body)
    assert len([r for r in sh.of_type(rp, run, "evidence.integrity") if r["payload"]["sha"] == head]) == 1
    assert len([r for r in sh.of_type(rp, run, "evidence.verify") if r["payload"]["result"] == "incomplete" and r["payload"]["sha"] == head]) == 5


def test_8_double_triple_quadruple_and_9_missing_integrity_status(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (8″)·(8‴)·(8⁗)·(9): 커밋 후 kill 중복 없음, `jobs[i]` incomplete seq, integrity 삭제 변조 시 done 불가 + status 안내."""
    rp, body = _setup_single(af_bin, tmp_path)
    run = body["run"]
    head = vh.work(rp, body, {"flag.txt": "x\n", "a.txt": "1\n"})
    killed = vh.cont(rp, body, extra_env={"AF_TEST_KILL_AFTER": "evidence.verify"})
    assert killed.returncode == -9
    records_after = vh.records(rp, body)
    inc = [r for r in records_after if r["type"] == "evidence.verify" and r["payload"]["result"] == "incomplete"]
    ints = [r for r in records_after if r["type"] == "evidence.integrity"]
    assert len(ints) == 1 and len(inc) == 1 and ints[0]["seq"] < inc[0]["seq"]
    vh.cont(rp, body)
    assert len([r for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]) == 1

    ledger = sh.ledger_path(rp, run)
    recs = lf.read_records(ledger)
    stripped = []
    for rec in recs:
        if rec["type"] in ("evidence.integrity", "run.done"):
            continue
        item = {"ts": rec["ts"], "actor": rec["actor"], "type": rec["type"], "payload": rec["payload"], "schema": rec["schema"]}
        if "task" in rec:
            item["task"] = rec["task"]
        if "attempt" in rec:
            item["attempt"] = rec["attempt"]
        stripped.append(item)
    ledger.write_bytes(lf.ledger_bytes(lf.seal(run, stripped)))
    blocked = vh.cont(rp, body)
    assert vh.decision(blocked) == {"decision": "blocked", "reason": "done_unmet", "missing": ["integrity"]}, blocked.stdout
    st = sh.af(rp, "status", "--run", run)
    assert st.returncode == 0
    assert "integrity" in st.stdout.lower(), st.stdout


def test_8_fifth_reservation_dir_fsync_failure_seam_resumes_without_duplicate(af_seam_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (8⁵): rename 뒤 디렉터리 fsync 실패 seam 시 오류로 끝나고 재진입이 원장 재독으로 integrity 중복 없이 진행한다."""
    rp, body = _setup_single(af_seam_bin, tmp_path, spec_text="# SPEC\n\n- S1: the change works (verify: manual)\n")
    head = vh.work(rp, body, {"flag.txt": "x\n", "a.txt": "1\n"})
    err = vh.cont(rp, body, extra_env={"AF_TEST_VERIFY_RESERVATION_FAULT": "after_rename"})
    assert err.returncode != 0
    vh.cont(rp, body)
    assert len([r for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]) == 1


def test_10_f9_pre_lock_barrier_writes_singleton_integrity_batch_when_members_empty(af_seam_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (10) F9: verify job 선택 뒤 예약 lock 재독 전 다른 continue가 member를 확정하면 `members == 0`에서도 `[integrity]` 한 건 batch를 써서 `done`에 도달한다."""
    rp, body = _setup_single(af_seam_bin, tmp_path)
    run = body["run"]
    head = vh.work(rp, body, {"flag.txt": "x\n", "a.txt": "1\n"})
    barrier = tmp_path / "f9-barrier"
    barrier.mkdir()

    def race_and_release():
        deadline = time.time() + 10.0
        while not (barrier / "ready").exists():
            assert time.time() < deadline
            time.sleep(0.02)
        ledger = sh.ledger_path(rp, run)
        records = lf.read_records(ledger)
        tree_hash = rp.git("rev-parse", f"{head}^{{tree}}", cwd=vh.ws(body)).strip()
        raw = []
        for rec in records:
            item = {"ts": rec["ts"], "actor": rec["actor"], "type": rec["type"], "payload": rec["payload"], "schema": rec["schema"]}
            if "task" in rec:
                item["task"] = rec["task"]
            if "attempt" in rec:
                item["attempt"] = rec["attempt"]
            raw.append(item)
        raw.append({"ts": "2026-01-01T00:00:05Z", "actor": {"kind": "controller"}, "type": "evidence.verify", "payload": {"sha": head, "tree_hash": tree_hash, "stack_id": "default", "result": "green", "flaky": False}, "schema": lf.SCHEMA})
        raw.append({"ts": "2026-01-01T00:00:05Z", "actor": {"kind": "controller"}, "type": "evidence.spec", "payload": {"spec_id": "S1", "spec_rev": 1, "sha": head, "verifier": {"kind": "test", "target": "test_flag"}, "met": True}, "schema": lf.SCHEMA})
        ledger.write_bytes(lf.ledger_bytes(lf.seal(run, raw)))
        (barrier / "release").write_text("go", encoding="utf-8")

    t = threading.Thread(target=race_and_release, daemon=True)
    t.start()
    res = vh.cont(rp, body, extra_env={"AF_TEST_VERIFY_PRE_LOCK_BARRIER": str(barrier)})
    t.join(timeout=10)
    assert res.returncode == 0, res.stderr
    assert len([r for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == head]) == 1
    assert not [r for r in vh.of_type(rp, body, "evidence.verify") if r["payload"]["result"] == "incomplete" and r["payload"]["sha"] == head]
    assert vh.decision(res) == {"decision": "done"} or vh.decision(vh.cont(rp, body)) == {"decision": "done"}


def test_11b_f5_corrupt_non_member_pin_at_integrity_barrier_writes_nothing(af_seam_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U16 (11b) F5: 이번 member가 아닌 이미 settled된 stack 사본이 관측 뒤 integrity 계산 직전 손상되면 integrity도 incomplete도 쓰지 않고 다음 관측에서 `bundle_invalid`가 된다."""
    rp = sh.setup(af_seam_bin, tmp_path, files={"a/gate.py": "pass\n", "b/gate.py": "pass\n"})
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / "f.yaml",
        vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], pid="f", judge_inputs=["**/gate.py"]),
    )
    sh.team(rp, "schema: 1\nstacks:\n  - {id: a, profile: f, root: a}\n  - {id: b, profile: f, root: b}\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run = body["run"]
    sh.to_work(rp, run, ws=sh.ws_of(body))
    head = vh.work(rp, body, {"b/x.txt": "2\n"})
    tree_hash = rp.git("rev-parse", f"{head}^{{tree}}", cwd=vh.ws(body)).strip()

    entered = sh.cont(rp, run, extra_env={"AF_TEST_KILL_BEFORE": "evidence.integrity"})
    assert entered.returncode == -9
    ledger = sh.ledger_path(rp, run)
    records = lf.read_records(ledger)
    raw = []
    for rec in records:
        item = {"ts": rec["ts"], "actor": rec["actor"], "type": rec["type"], "payload": rec["payload"], "schema": rec["schema"]}
        if "task" in rec:
            item["task"] = rec["task"]
        if "attempt" in rec:
            item["attempt"] = rec["attempt"]
        raw.append(item)
    raw.append({"ts": "2026-01-01T00:00:05Z", "actor": {"kind": "controller"}, "type": "evidence.verify", "payload": {"sha": head, "tree_hash": tree_hash, "stack_id": "a", "result": "green", "flaky": False}, "schema": lf.SCHEMA})
    ledger.write_bytes(lf.ledger_bytes(lf.seal(run, raw)))

    barrier = tmp_path / "f5-barrier"
    barrier.mkdir()
    copy_a = rp.common / "agent-flow" / "runs" / run / "bundle" / "profile.a.json"

    def corrupt_settled_pin():
        deadline = time.time() + 10.0
        while not (barrier / "ready").exists():
            assert time.time() < deadline
            time.sleep(0.02)
        copy_a.write_text('{"corrupt": true}\n', encoding="utf-8")
        (barrier / "release").write_text("go", encoding="utf-8")

    t = threading.Thread(target=corrupt_settled_pin, daemon=True)
    t.start()
    vh.cont(rp, body, extra_env={"AF_TEST_VERIFY_PRE_INTEGRITY_BARRIER": str(barrier)})
    t.join(timeout=10)
    assert not vh.of_type(rp, body, "evidence.integrity")
    assert not [r for r in vh.of_type(rp, body, "evidence.verify") if r["payload"]["result"] == "incomplete"]
    next_res = vh.cont(rp, body)
    assert vh.decision(next_res) == {"decision": "blocked", "reason": "bundle_invalid"}, next_res.stdout
