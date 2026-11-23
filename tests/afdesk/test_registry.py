from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import pwd
import select
import shlex
import shutil
import signal
import subprocess
import sys
import time
import uuid

from afdesk import harness


def _req_id() -> str:
    return str(uuid.uuid4())


def _with_outer_disable(env: dict | None = None) -> dict:
    out = dict(env or {})
    if "AF_TEST_DISABLE" not in out and os.environ.get("AF_TEST_DISABLE"):
        out["AF_TEST_DISABLE"] = os.environ["AF_TEST_DISABLE"]
    return out


def _repo_id(common: Path) -> str:
    canonical = str(common.resolve())
    return hashlib.sha256(canonical.encode("utf-8")).hexdigest()[:12]


def _spec_file(base: Path) -> Path:
    p = base / "spec.md"
    if not p.exists():
        p.write_text(harness.DEFAULT_SPEC, encoding="utf-8")
    return p


def _read_project_json(common: Path) -> dict:
    pj = common / "agent-flow" / "project.json"
    assert pj.is_file(), f"project.json missing at {pj}"
    return json.loads(pj.read_text(encoding="utf-8"))


def test_project_add_list_remove(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    expected_id = _repo_id(repo.common)

    res_add = harness.run_af_env(
        ["project", "add"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_add.returncode == 0, res_add.stderr
    data_add = json.loads(res_add.stdout)
    assert data_add["project"]["id"] == expected_id
    assert data_add["project"]["path"] == str(repo.path.resolve())
    assert data_add["added"] is True
    assert "kit" in data_add

    pj = _read_project_json(repo.common)
    assert pj["schema"] == 1
    assert pj["id"] == expected_id
    assert pj["state_root"] == str(state.resolve())

    res_list = harness.run_af_env(
        ["project", "list"],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_list.returncode == 0, res_list.stderr
    data_list = json.loads(res_list.stdout)
    assert any(p["id"] == expected_id for p in data_list["projects"])

    res_rm = harness.run_af_env(
        ["project", "remove", expected_id],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_rm.returncode == 0, res_rm.stderr
    assert not (repo.common / "agent-flow" / "project.json").exists()

    res_list2 = harness.run_af_env(
        ["project", "list"],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_list2.returncode == 0, res_list2.stderr
    data_list2 = json.loads(res_list2.stdout)
    assert not any(p["id"] == expected_id for p in data_list2["projects"])

    res_add2 = harness.run_af_env(
        ["project", "add"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_add2.returncode == 0, res_add2.stderr
    data_add2 = json.loads(res_add2.stdout)
    assert data_add2["project"]["id"] == expected_id


def test_project_remove_refuses_busy(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    expected_id = _repo_id(repo.common)

    harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)

    req_id = _req_id()
    r = harness.start_run(repo, request_id=req_id, origin="card:busy", binary=af, state_root=state, home=home)
    assert r.run_id is not None

    res_rm = harness.run_af_env(
        ["project", "remove", expected_id],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_rm.returncode == 2, res_rm.stdout
    assert "project_busy" in res_rm.stderr

    res_abort = harness.run_af_env(
        ["abort", "--run", r.run_id],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_abort.returncode == 0, res_abort.stderr

    seam_af = harness.seam_af_bin()
    req_queued = _req_id()
    res_queued = harness.run_af_env(
        ["start", "--request-id", req_queued, "--origin", "card:queued", "--composition", "core-stage1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=seam_af,
        env={"AF_TEST_FAULT": "start.requested:fail"},
    )
    assert res_queued.returncode != 0

    res_rm_queued = harness.run_af_env(
        ["project", "remove", expected_id],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_rm_queued.returncode == 2, res_rm_queued.stdout
    assert "project_busy" in res_rm_queued.stderr

    harness.run_af_env(["abort", "--request", req_queued], cwd=repo.path, state_root=state, home=home, binary=af)

    control_bytes_before = (repo.common / "agent-flow" / "control.jsonl").read_bytes()
    run_bytes_before = (repo.common / "agent-flow" / "runs" / r.run_id / "ledger.jsonl").read_bytes()

    res_rm2 = harness.run_af_env(
        ["project", "remove", expected_id],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_rm2.returncode == 0, res_rm2.stderr
    assert not (repo.common / "agent-flow" / "project.json").exists()
    assert (repo.common / "agent-flow" / "control.jsonl").read_bytes() == control_bytes_before
    assert (repo.common / "agent-flow" / "runs" / r.run_id / "ledger.jsonl").read_bytes() == run_bytes_before


def test_project_rebind_retries_after_add_record(tmp_path: Path):
    af = harness.seam_af_bin()
    s1 = tmp_path / "state1"
    s2 = tmp_path / "state2"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home, install=False)
    project_id = _repo_id(repo.common)

    def af_at(root: Path, args: list[str], env: dict | None = None):
        return harness.run_af_env(args, cwd=repo.path, state_root=root, home=home, binary=af, env=env)

    added = af_at(s1, ["project", "add"])
    assert added.returncode == 0, added.stderr

    interrupted_add = af_at(s2, ["project", "add", "--rebind"], {"AF_TEST_FAULT": "project.added:fail"})
    assert interrupted_add.returncode == 1, interrupted_add.stdout + interrupted_add.stderr
    assert _read_project_json(repo.common)["state_root"] == str(s1.resolve())
    added_record = json.loads((s2 / "control.jsonl").read_text(encoding="utf-8").splitlines()[-1])
    assert added_record["type"] == "project.added" and added_record["payload"]["id"] == project_id
    s1_records = [json.loads(line) for line in (s1 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    assert not any(r["type"] == "project.removed" for r in s1_records)
    assert json.loads(af_at(s2, ["project", "list"]).stdout)["projects"] == []
    assert [p["id"] for p in json.loads(af_at(s1, ["project", "list"]).stdout)["projects"]] == [project_id]
    board_s1 = af_at(s1, ["status", "--board"])
    assert board_s1.returncode == 0, board_s1.stderr
    assert json.loads(board_s1.stdout)["project"]["registered"] is True
    doc_s1 = af_at(s1, ["doctor"])
    assert doc_s1.returncode in (0, 1), doc_s1.stderr
    assert json.loads(doc_s1.stdout)["doctor"]["project"]["registered"] is True

    interrupted = af_at(s2, ["project", "add", "--rebind"], {"AF_TEST_FAULT": "project.rebind.removed:kill"})
    assert interrupted.returncode == -signal.SIGKILL, interrupted.stdout + interrupted.stderr
    assert _read_project_json(repo.common)["state_root"] == str(s1.resolve())
    removed_bytes = (s1 / "control.jsonl").read_bytes()
    removed_record = json.loads(removed_bytes.splitlines()[-1])
    assert removed_record["type"] == "project.removed" and removed_record["payload"]["id"] == project_id
    added_records = [json.loads(line) for line in (s2 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    assert [r for r in added_records if r["type"] == "project.added"] == [added_record]
    assert [p["id"] for p in json.loads(af_at(s2, ["project", "list"]).stdout)["projects"]] == [project_id]
    assert json.loads(af_at(s1, ["project", "list"]).stdout)["projects"] == []
    board_s1_after = af_at(s1, ["status", "--board"])
    assert board_s1_after.returncode == 0, board_s1_after.stderr
    assert json.loads(board_s1_after.stdout)["project"]["registered"] is False
    doc_s1_after = af_at(s1, ["doctor"])
    assert doc_s1_after.returncode in (0, 1), doc_s1_after.stderr
    assert json.loads(doc_s1_after.stdout)["doctor"]["project"]["registered"] is False

    retried = af_at(s2, ["project", "add", "--rebind"])
    assert retried.returncode == 0, retried.stdout + retried.stderr
    assert _read_project_json(repo.common)["state_root"] == str(s2.resolve())
    assert (s1 / "control.jsonl").read_bytes() == removed_bytes
    added_records = [json.loads(line) for line in (s2 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    assert [r for r in added_records if r["type"] == "project.added"] == [added_record]
    board_s2 = af_at(s2, ["status", "--board"])
    assert board_s2.returncode == 0, board_s2.stderr
    assert json.loads(board_s2.stdout)["project"]["registered"] is True
    doc_s2 = af_at(s2, ["doctor"])
    assert doc_s2.returncode in (0, 1), doc_s2.stderr
    assert json.loads(doc_s2.stdout)["doctor"]["project"]["registered"] is True

    moved = tmp_path / "moved"
    repo.path.rename(moved)
    refused = harness.run_af_env(["project", "add"], cwd=moved, state_root=s2, home=home, binary=af)
    assert refused.returncode == 2 and "project_moved" in refused.stderr, refused.stderr
    interrupted = harness.run_af_env(
        ["project", "add", "--rebind"], cwd=moved, state_root=s2, home=home, binary=af,
        env={"AF_TEST_FAULT": "project.rebind.removed:kill"},
    )
    assert interrupted.returncode == -signal.SIGKILL, interrupted.stdout + interrupted.stderr
    assert _read_project_json(moved / ".git")["id"] == project_id
    rebound = harness.run_af_env(["project", "add", "--rebind"], cwd=moved, state_root=s2, home=home, binary=af)
    assert rebound.returncode == 0, rebound.stderr
    new_id = _repo_id(moved / ".git")
    assert new_id != project_id
    assert _read_project_json(moved / ".git")["id"] == new_id
    listing = harness.run_af_env(["project", "list"], cwd=home, state_root=s2, home=home, binary=af)
    assert listing.returncode == 0, listing.stderr
    assert [project["id"] for project in json.loads(listing.stdout)["projects"]] == [new_id]


def test_project_remove_retries_after_removal_record(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    project_id = _repo_id(repo.common)
    added = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert added.returncode == 0, added.stderr

    interrupted = harness.run_af_env(
        ["project", "remove", project_id], cwd=home, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT": "project.removed:kill"},
    )
    assert interrupted.returncode == -signal.SIGKILL, interrupted.stdout + interrupted.stderr
    ledger = state / "control.jsonl"
    removed_bytes = ledger.read_bytes()
    removed = json.loads(removed_bytes.splitlines()[-1])
    assert removed["type"] == "project.removed" and removed["payload"]["id"] == project_id
    assert _read_project_json(repo.common)["id"] == project_id
    listed = harness.run_af_env(["project", "list"], cwd=home, state_root=state, home=home, binary=af)
    assert listed.returncode == 0 and json.loads(listed.stdout)["projects"] == [], listed.stderr
    board_after_rm = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert board_after_rm.returncode == 0, board_after_rm.stderr
    assert json.loads(board_after_rm.stdout)["project"]["registered"] is False
    doc_after_rm = harness.run_af_env(["doctor"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert doc_after_rm.returncode in (0, 1), doc_after_rm.stderr
    assert json.loads(doc_after_rm.stdout)["doctor"]["project"]["registered"] is False

    retried = harness.run_af_env(
        ["project", "remove", str(repo.path)], cwd=home, state_root=state, home=home, binary=af,
    )
    assert retried.returncode == 0, retried.stdout + retried.stderr
    assert not (repo.common / "agent-flow" / "project.json").exists()
    assert ledger.read_bytes() == removed_bytes


def test_remove_checks_busy_after_interrupted_rebind(tmp_path: Path):
    af = harness.seam_af_bin()
    s1, s2 = tmp_path / "state1", tmp_path / "state2"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home)
    run = harness.start_run(repo, env=_with_outer_disable())
    assert run.run_id is not None
    project_id = _repo_id(repo.common)
    interrupted = harness.run_af_env(
        ["project", "add", "--rebind"], cwd=repo.path, state_root=s2, home=home, binary=af,
        env={"AF_TEST_FAULT": "project.rebind.removed:kill"},
    )
    assert interrupted.returncode == -signal.SIGKILL, interrupted.stdout + interrupted.stderr

    for sr in (s1, s2):
        removed = harness.run_af_env(
            ["project", "remove", project_id], cwd=home, state_root=sr, home=home, binary=af,
        )
        assert removed.returncode == 2, removed.stdout + removed.stderr
        assert "project_busy" in removed.stderr
    assert _read_project_json(repo.common)["state_root"] == str(s1.resolve())
    aborted = harness.run_af_env(
        ["abort", "--run", run.run_id], cwd=repo.path, state_root=s1, home=home, binary=af,
    )
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr


def test_rebind_interrupt_keeps_active_run_discoverable_by_reconcile_all(tmp_path: Path):
    af = harness.seam_af_bin()
    s1, s2 = tmp_path / "state1", tmp_path / "state2"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home)
    harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s1, home=home, binary=af)
    disable_env = {"AF_TEST_DISABLE": "guard,sup_watch,timer,sweep"}

    req1 = _req_id()
    run1 = harness.start_run(repo, request_id=req1, binary=af, state_root=s1, home=home, env=disable_env)
    assert run1.run_id is not None
    aborted1 = harness.run_af_env(
        ["abort", "--request", req1],
        cwd=repo.path,
        state_root=s1,
        home=home,
        binary=af,
        env={**disable_env, "AF_TEST_FAULT": "abort.intent_written:kill"},
    )
    assert aborted1.returncode == -signal.SIGKILL, aborted1.stderr

    interrupted_add = harness.run_af_env(
        ["project", "add", "--rebind"],
        cwd=repo.path,
        state_root=s2,
        home=home,
        binary=af,
        env={"AF_TEST_FAULT": "project.added:fail"},
    )
    assert interrupted_add.returncode == 1, interrupted_add.stderr
    rec_s1 = harness.run_af_env(["reconcile", "--all"], cwd=home, state_root=s1, home=home, binary=af)
    assert rec_s1.returncode == 0, rec_s1.stdout + rec_s1.stderr
    assert any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, run1.run_id))

    req2 = _req_id()
    run2 = harness.start_run(repo, request_id=req2, binary=af, state_root=s1, home=home, env=disable_env)
    assert run2.run_id is not None
    aborted2 = harness.run_af_env(
        ["abort", "--request", req2],
        cwd=repo.path,
        state_root=s1,
        home=home,
        binary=af,
        env={**disable_env, "AF_TEST_FAULT": "abort.intent_written:kill"},
    )
    assert aborted2.returncode == -signal.SIGKILL, aborted2.stderr

    interrupted_rm = harness.run_af_env(
        ["project", "add", "--rebind"],
        cwd=repo.path,
        state_root=s2,
        home=home,
        binary=af,
        env={"AF_TEST_FAULT": "project.rebind.removed:kill"},
    )
    assert interrupted_rm.returncode == -signal.SIGKILL, interrupted_rm.stderr
    rec_s2 = harness.run_af_env(["reconcile", "--all"], cwd=home, state_root=s2, home=home, binary=af)
    assert rec_s2.returncode == 0, rec_s2.stdout + rec_s2.stderr
    assert any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, run2.run_id))


def test_rebind_after_move_recovers_from_home(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    disabled = {"AF_TEST_DISABLE": "guard,sup_watch,timer,sweep"}
    run = harness.start_run(repo, env=disabled)
    aborted = harness.run_af_env(
        ["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
        env={**disabled, "AF_TEST_FAULT": "abort.intent_written:kill"},
    )
    assert aborted.returncode == -signal.SIGKILL, aborted.stderr

    moved = tmp_path / "moved"
    repo.path.rename(moved)
    interrupted = harness.run_af_env(
        ["project", "add", "--rebind"], cwd=moved, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT": "project.added:fail"},
    )
    assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr
    reconciled = harness.run_af_env(["reconcile", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr
    assert any(r["type"] == "run.aborted" for r in harness.ledger_records(moved / ".git", run.run_id))


def test_rebind_supersedes_interrupted_destination(tmp_path: Path):
    af = harness.seam_af_bin()
    s1, s2, s3 = (tmp_path / f"state{i}" for i in range(1, 4))
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home, install=False)
    project_id = _repo_id(repo.common)
    added = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s1, home=home, binary=af)
    assert added.returncode == 0, added.stderr
    for root, point, rc in ((s2, "project.added:fail", 1), (s3, "project.rebind.removed:kill", -signal.SIGKILL)):
        interrupted = harness.run_af_env(
            ["project", "add", "--rebind"], cwd=repo.path, state_root=root, home=home, binary=af,
            env={"AF_TEST_FAULT": point},
        )
        assert interrupted.returncode == rc, interrupted.stdout + interrupted.stderr
    for root, expected in ((s1, []), (s2, []), (s3, [project_id])):
        result = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=root, home=home, binary=af)
        assert result.returncode == 0, result.stderr
        assert [p["id"] for p in json.loads(result.stdout)["projects"]] == expected

    retried = harness.run_af_env(["project", "add", "--rebind"], cwd=repo.path, state_root=s3, home=home, binary=af)
    assert retried.returncode == 0, retried.stderr
    assert _read_project_json(repo.common)["state_root"] == str(s3.resolve())
    superseded = [json.loads(line)["type"] for line in (s2 / "control.jsonl").read_text().splitlines()]
    assert superseded[-1] == "project.removed"


def test_remove_provisional_registration_after_move_retires_old_path(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    added = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert added.returncode == 0, added.stderr
    moved = tmp_path / "moved"
    repo.path.rename(moved)
    interrupted = harness.run_af_env(
        ["project", "add", "--rebind"], cwd=moved, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT": "project.added:fail"},
    )
    assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr

    removed = harness.run_af_env(["project", "remove", str(moved)], cwd=home, state_root=state, home=home, binary=af)
    assert removed.returncode == 0, removed.stdout + removed.stderr
    reconciled = harness.run_af_env(["reconcile", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr
    assert not (moved / ".git/agent-flow/project.json").exists()


def test_auto_registration_pin_write_failure_does_not_abort_start(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    run = harness.start_run(repo, env={"AF_TEST_FAULT": "project.pin_write:fail"})
    assert "warning" in run.result.stderr and "write project.json" in run.result.stderr
    assert not (repo.common / "agent-flow/project.json").exists()
    assert harness.ledger_records(repo.common, run.run_id)[0]["type"] == "run.created"
    added = json.loads((state / "control.jsonl").read_text().splitlines()[-1])
    assert added["type"] == "project.added" and added["payload"]["auto"] is True


def test_auto_register_on_first_start(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home)
    id1 = _repo_id(repo1.common)
    assert not (repo1.common / "agent-flow" / "project.json").exists()

    run1 = harness.start_run(
        repo1, composition="core-stage1", binary=af, state_root=state, home=home,
        extra_args=("--no-approval",), env=_with_outer_disable({"AF_HUMAN_SURFACE": None}),
    )
    assert run1.run_id is not None
    assert (repo1.common / "agent-flow" / "project.json").exists()
    pj1 = _read_project_json(repo1.common)
    assert pj1["id"] == id1

    global_ctl = state / "control.jsonl"
    assert global_ctl.is_file()
    global_lines = [json.loads(line) for line in global_ctl.read_text(encoding="utf-8").splitlines() if line.strip()]
    added_record = next(r for r in global_lines if r.get("type") == "project.added" and r.get("payload", {}).get("id") == id1)
    assert added_record["payload"].get("auto") is True
    assert added_record["payload"]["by"] == "ci"

    board1 = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)
    assert board1.returncode == 0, board1.stderr
    registered = next(p for p in json.loads(board1.stdout)["projects"] if p["id"] == id1)
    single = harness.run_af_env(["status", "--board"], cwd=repo1.path, state_root=state, home=home, binary=af)
    assert single.returncode == 0, single.stderr
    for board in (registered["board"], json.loads(single.stdout)):
        card, = board["cards"]
        assert card["key"] == f"run:{run1.run_id}"
        assert card["origin"] is None and card["run"] == run1.run_id
        assert card["card_state"] == board["runs"][0]["card_state"]

    list1 = harness.run_af_env(["project", "list"], cwd=home, state_root=state, home=home, binary=af)
    assert list1.returncode == 0
    assert any(p["id"] == id1 for p in json.loads(list1.stdout)["projects"])

    repo2 = harness.new_repo(tmp_path / "repo2", binary=af, state_root=state, home=home)
    id2 = _repo_id(repo2.common)
    harness.start_run(repo2, request_id=_req_id(), origin="card:r2", composition="core-stage1", binary=af, state_root=state, home=home)
    assert (repo2.common / "agent-flow" / "project.json").exists()
    assert _read_project_json(repo2.common)["id"] == id2
    global_lines = [json.loads(line) for line in global_ctl.read_text(encoding="utf-8").splitlines() if line.strip()]
    assert any(r["type"] == "project.added" and r["payload"]["id"] == id2 and r["payload"]["auto"] is True for r in global_lines)
    board2 = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)
    assert board2.returncode == 0, board2.stderr
    assert any(p["id"] == id2 for p in json.loads(board2.stdout)["projects"])

    repo_scope = harness.new_repo(tmp_path / "repo_scope", binary=af, state_root=state, home=home, install=False)
    id_scope = _repo_id(repo_scope.common)
    scope_state = tmp_path / "scope-state"
    scope_root = harness.default_cgroup_parent() / f"afdesk-scope-{uuid.uuid4().hex}"
    try:
        initialized = harness.run_af_env(["scope", "init", "--root", str(scope_root)], cwd=repo_scope.path, state_root=scope_state, home=home, binary=af)
        assert initialized.returncode == 0, initialized.stdout + initialized.stderr
        assert not (repo_scope.common / "agent-flow" / "project.json").exists()
        list_after_scope = harness.run_af_env(["project", "list"], cwd=home, state_root=state, home=home, binary=af)
        assert list_after_scope.returncode == 0, list_after_scope.stderr
        assert any(p["id"] == id2 for p in json.loads(list_after_scope.stdout)["projects"])
        assert not any(p["id"] == id_scope for p in json.loads(list_after_scope.stdout)["projects"])
        scope_projects = harness.run_af_env(["project", "list"], cwd=home, state_root=scope_state, home=home, binary=af)
        assert scope_projects.returncode == 0, scope_projects.stderr
        assert json.loads(scope_projects.stdout)["projects"] == []
    finally:
        harness.cleanup_scope_root(scope_root)

    repo_disabled = harness.new_repo(tmp_path / "repo_disabled", binary=af, state_root=state, home=home)
    id_disabled = _repo_id(repo_disabled.common)
    harness.start_run(
        repo_disabled,
        composition="core-stage1",
        binary=af,
        state_root=state,
        home=home,
        env={"AF_TEST_DISABLE": "auto_register"},
    )
    assert not (repo_disabled.common / "agent-flow" / "project.json").exists()


def test_status_all_groups_by_project(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home)
    repo2 = harness.new_repo(tmp_path / "repo2", binary=af, state_root=state, home=home)
    id1 = _repo_id(repo1.common)
    id2 = _repo_id(repo2.common)

    harness.run_af_env(["project", "add"], cwd=repo1.path, state_root=state, home=home, binary=af)
    harness.run_af_env(["project", "add"], cwd=repo2.path, state_root=state, home=home, binary=af)

    r1 = harness.start_run(repo1, composition="core-stage1", binary=af, state_root=state, home=home)
    r2 = harness.start_run(repo2, composition="core-stage1", binary=af, state_root=state, home=home)

    res = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)
    assert res.returncode == 0, res.stderr
    board = json.loads(res.stdout)
    assert board["schema"] == "af-board/1"
    projects = {p["id"]: p for p in board["projects"]}
    assert id1 in projects
    assert id2 in projects

    runs1 = [x["run"] for x in projects[id1]["board"]["runs"]]
    runs2 = [x["run"] for x in projects[id2]["board"]["runs"]]
    assert r1.run_id in runs1
    assert r2.run_id in runs2


def test_status_all_same_from_anywhere(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home)
    repo2 = harness.new_repo(tmp_path / "repo2", binary=af, state_root=state, home=home)
    harness.run_af_env(["project", "add"], cwd=repo1.path, state_root=state, home=home, binary=af)
    harness.run_af_env(["project", "add"], cwd=repo2.path, state_root=state, home=home, binary=af)

    harness.start_run(repo1, composition="core-stage1", binary=af, state_root=state, home=home, env=_with_outer_disable())
    harness.start_run(repo2, composition="core-stage1", binary=af, state_root=state, home=home)

    res_a = harness.run_af_env(["status", "--all", "--board"], cwd=repo1.path, state_root=state, home=home, binary=af)
    res_b = harness.run_af_env(["status", "--all", "--board"], cwd=repo2.path, state_root=state, home=home, binary=af)
    res_h = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)

    assert res_a.returncode == 0
    assert res_b.returncode == 0
    assert res_h.returncode == 0

    json_a = json.loads(res_a.stdout)
    json_b = json.loads(res_b.stdout)
    json_h = json.loads(res_h.stdout)

    json_a.pop("self", None)
    json_b.pop("self", None)
    json_h.pop("self", None)

    bytes_a = json.dumps(json_a, sort_keys=True)
    bytes_b = json.dumps(json_b, sort_keys=True)
    bytes_h = json.dumps(json_h, sort_keys=True)

    assert bytes_a == bytes_b == bytes_h


def test_project_flag_same_bytes_from_other_dir(tmp_path: Path):
    af = harness.seam_af_bin()
    base_dir = tmp_path / "scenario"
    state = base_dir / "state"
    home = base_dir / "home"
    repo_dir = base_dir / "repo"
    clock_file = base_dir / "clock"
    seed_file = base_dir / "seed"
    det_env = {
        "AF_TEST_IDENTITY": "path",
        "AF_TEST_ID_SEED": str(seed_file),
        "AF_TEST_CLOCK": str(clock_file),
        "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
    }
    req_id = "0192f3a4-5b6c-7000-8000-000000000001"

    def run_scenario(use_project_flag: bool) -> tuple[bytes, bytes]:
        base_dir.mkdir()
        clock_file.write_text("1000\n", encoding="utf-8")
        seed_file.write_text("constant_seed_for_k12_test\n", encoding="utf-8")
        repo = harness.new_repo(
            repo_dir, binary=af, state_root=state, home=home, env=det_env, commit_date="1735689600 +0000",
        )
        added = harness.run_af_env(
            ["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af, env=det_env,
        )
        assert added.returncode == 0, added.stderr

        selector = ["--project", _repo_id(repo.common)] if use_project_flag else []
        cwd = home if use_project_flag else repo.path
        started = harness.run_af_env(
            [*selector, "start", "--request-id", req_id, "--origin", "card:s1", "--composition", "core-stage1"],
            cwd=cwd, state_root=state, home=home, binary=af, env=det_env,
        )
        assert started.returncode == 0, started.stderr
        aborted = harness.run_af_env(
            [*selector, "abort", "--request", req_id],
            cwd=cwd, state_root=state, home=home, binary=af, env=det_env,
        )
        assert aborted.returncode == 0, aborted.stderr

        runtime = repo.common / "agent-flow"
        runs = [p for p in (runtime / "runs").iterdir() if p.is_dir()]
        assert len(runs) == 1
        return (runtime / "control.jsonl").read_bytes(), (runs[0] / "ledger.jsonl").read_bytes()

    control_bytes_1, ledger_bytes_1 = run_scenario(use_project_flag=False)
    shutil.rmtree(base_dir)
    control_bytes_2, ledger_bytes_2 = run_scenario(use_project_flag=True)
    assert control_bytes_1 == control_bytes_2
    assert ledger_bytes_1 == ledger_bytes_2


def test_reconcile_all_covers_registered(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home)
    repo2 = harness.new_repo(tmp_path / "repo2", binary=af, state_root=state, home=home)
    harness.run_af_env(["project", "add"], cwd=repo1.path, state_root=state, home=home, binary=af)
    harness.run_af_env(["project", "add"], cwd=repo2.path, state_root=state, home=home, binary=af)

    req1 = _req_id()
    req2 = _req_id()
    harness.start_run(repo1, request_id=req1, origin="card:c1", composition="core-stage1", binary=af, state_root=state, home=home)
    harness.start_run(repo2, request_id=req2, origin="card:c2", composition="core-stage1", binary=af, state_root=state, home=home)

    abort_env = {
        "AF_TEST_DISABLE": "guard,sup_watch,timer,sweep",
        "AF_TEST_FAULT": "abort.intent_written:kill",
    }
    for repo, request_id in ((repo1, req1), (repo2, req2)):
        aborted = harness.run_af_env(
            ["abort", "--request", request_id],
            cwd=repo.path, state_root=state, home=home, binary=af, env=abort_env,
        )
        assert aborted.returncode == -signal.SIGKILL, aborted.stderr

    res_doc_before = harness.run_af_env(["doctor", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert res_doc_before.returncode == 0, res_doc_before.stderr
    doc_before = json.loads(res_doc_before.stdout)
    assert len(doc_before["projects"]) == 2
    for p in doc_before["projects"]:
        assert len(p["pending_cleanup"]) > 0

    res_rec = harness.run_af_env(["reconcile", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert res_rec.returncode == 0, res_rec.stderr

    res_doc = harness.run_af_env(["doctor", "--all"], cwd=home, state_root=state, home=home, binary=af)
    assert res_doc.returncode == 0, res_doc.stderr
    doc = json.loads(res_doc.stdout)
    assert len(doc["projects"]) == 2
    for p in doc["projects"]:
        assert p["pending_cleanup"] == []


def test_reconcile_all_reports_corrupt_registry_from_home(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home, install=False)
    added = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert added.returncode == 0, added.stderr
    result = harness.run_af_env(
        ["reconcile", "--all"], cwd=home, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT": "global_control.corrupt_on_read:fail"},
    )
    assert result.returncode == 4, result.stdout + result.stderr
    body = json.loads(result.stdout)
    assert body["run"] == body["desired"] == "all"
    assert body["converged"] is False
    assert len(body["pending"]) == 1
    assert body["pending"][0]["what"] == "ledger_unreadable"
    assert body["pending"][0]["why"].startswith("global_control_ledger:")


def test_corrupt_registration_keeps_local_recovery_and_board_available(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    disabled = {"AF_TEST_DISABLE": "guard,sup_watch,timer,sweep"}
    for index, (fault, detail) in enumerate((
        ("project.pin_corrupt:fail", "corrupt"),
        ("project.pin_unsupported:fail", "unsupported"),
    )):
        repo = harness.new_repo(tmp_path / f"repo{index}", binary=af, state_root=state, home=home)
        run = harness.start_run(repo, env=disabled)
        pin = repo.common / "agent-flow/project.json"
        original = pin.read_bytes()

        status = harness.run_af_env(
            ["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": fault},
        )
        assert status.returncode == 0, status.stderr
        board = json.loads(status.stdout)
        assert [r["run"] for r in board["runs"]] == [run.run_id]
        assert detail in board["project"]["error"]
        doctor = harness.run_af_env(
            ["--project", _repo_id(repo.common), "doctor"], cwd=home, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": fault},
        )
        assert doctor.returncode in (0, 1), doctor.stderr
        assert detail in json.loads(doctor.stdout)["doctor"]["project"]["error"]

        aborted = harness.run_af_env(
            ["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
            env={**disabled, "AF_TEST_FAULT": f"{fault},abort.intent_written:kill"},
        )
        assert aborted.returncode == -signal.SIGKILL, aborted.stdout + aborted.stderr
        assert (repo.common / "agent-flow/runs" / run.run_id / "abort.intent").is_file()
        reconciled = harness.run_af_env(
            ["reconcile", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af,
            env={**disabled, "AF_TEST_FAULT": fault},
        )
        assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr
        assert any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, run.run_id))
        assert pin.read_bytes() == original

        status = harness.run_af_env(
            ["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af,
            env={"AF_TEST_FAULT": "global_control.corrupt_on_read:fail"},
        )
        assert status.returncode == 0, status.stderr
        board = json.loads(status.stdout)
        assert [(r["run"], r["desired"], r["cleanup"]["pending"]) for r in board["runs"]] == [(run.run_id, "aborted", [])]
        assert "global control ledger" in board["project"]["error"]
        assert board["project"]["state_root"] == str(state.resolve())


def test_reconcile_project_selection_and_current_unregistered_repo(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo1, repo2, repo3 = [
        harness.new_repo(tmp_path / name, binary=af, state_root=state, home=home)
        for name in ("repo1", "repo2", "repo3")
    ]

    def af_in(repo: harness.RepoContext, args: list[str], env: dict | None = None):
        return harness.run_af_env(args, cwd=repo.path, state_root=state, home=home, binary=af, env=env)

    def interrupt_abort(repo: harness.RepoContext, *, register: bool = True) -> str:
        disabled = "guard,sup_watch,timer,sweep"
        if not register:
            disabled += ",auto_register"
        req = _req_id()
        run = harness.start_run(repo, request_id=req, env={"AF_TEST_DISABLE": disabled})
        assert run.run_id is not None
        aborted = af_in(repo, ["abort", "--request", req], {
            "AF_TEST_DISABLE": disabled,
            "AF_TEST_FAULT": "abort.intent_written:kill",
        })
        assert aborted.returncode == -signal.SIGKILL, aborted.stderr
        return run.run_id

    def ended(repo: harness.RepoContext, run_id: str) -> bool:
        return any(r["type"] == "run.aborted" for r in harness.ledger_records(repo.common, run_id))

    run1 = interrupt_abort(repo1)
    run2 = interrupt_abort(repo2)
    run3 = interrupt_abort(repo3, register=False)
    assert not (repo3.common / "agent-flow" / "project.json").exists()
    assert not ended(repo1, run1) and not ended(repo2, run2) and not ended(repo3, run3)

    selected = af_in(repo2, ["--project", _repo_id(repo1.common), "reconcile"])
    assert selected.returncode == 0, selected.stdout + selected.stderr
    assert ended(repo1, run1)
    assert not ended(repo2, run2) and not ended(repo3, run3)

    run1_again = interrupt_abort(repo1)
    selected_all = af_in(repo1, ["reconcile", "--project", _repo_id(repo2.common), "--all"])
    assert selected_all.returncode == 0, selected_all.stdout + selected_all.stderr
    assert ended(repo2, run2)
    assert not ended(repo1, run1_again) and not ended(repo3, run3)

    all_projects = af_in(repo3, ["reconcile", "--all"])
    assert all_projects.returncode == 0, all_projects.stdout + all_projects.stderr
    assert ended(repo1, run1_again) and ended(repo3, run3)


def test_project_selectors_and_uninstall_respect_state_root_pin(tmp_path: Path):
    af = harness.seam_af_bin()
    s1, s2 = tmp_path / "state1", tmp_path / "state2"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / " repo ", binary=af, state_root=s1, home=home, install=False)
    added = harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s1, home=home, binary=af)
    assert added.returncode == 0, added.stderr
    project_id = _repo_id(repo.common)

    for selector in (" repo ", str(repo.path), project_id):
        cwd = repo.path if selector == project_id else tmp_path
        reconciled = harness.run_af_env(
            ["--project", selector, "reconcile", "--all"], cwd=cwd, state_root=s2, home=home, binary=af,
        )
        assert reconciled.returncode == 0, reconciled.stdout + reconciled.stderr

    for args, cwd in (
        (["uninstall"], repo.path),
        (["uninstall", "--root", str(repo.path), "--purge-state", "--apply"], home),
        (["--project", " repo ", "uninstall", "--purge-state", "--apply"], tmp_path),
        (["--project", project_id, "uninstall", "--purge-state", "--apply"], repo.path),
        (["install", "--ci"], repo.path),
        (["install", "--root", str(repo.path), "--ci"], home),
        (["--project", " repo ", "install", "--ci"], tmp_path),
        (["--project", project_id, "install", "--ci"], repo.path),
    ):
        result = harness.run_af_env(args, cwd=cwd, state_root=s2, home=home, binary=af)
        assert result.returncode == 78, result.stdout + result.stderr
        assert "state_root_mismatch" in result.stderr
        assert str(s1.resolve()) in result.stderr and str(s2.resolve()) in result.stderr
    assert not (s2 / "archive").exists()
    assert not (repo.common / "agent-flow" / "kit" / "kit.json").exists()


def test_state_root_pin(tmp_path: Path):
    af = harness.seam_af_bin()
    s1 = tmp_path / "state1"
    s2 = tmp_path / "state2"
    home = tmp_path / "home"

    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home)
    harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s1, home=home, binary=af)

    with harness.scope_root_ctx(binary=af, state_root=s1, home=home, repo=repo) as sroot:
        req_pin = _req_id()
        r = harness.start_run(
            repo,
            request_id=req_pin,
            origin="card:pin",
            composition="core-stage1",
            binary=af,
            state_root=s1,
            home=home,
            env=_with_outer_disable(),
        )
        assert r.run_id is not None

        res_exec_s2 = harness.run_af_env(
            ["scope", "exec", "--run", r.run_id, "--role", "worker", "--attempt", "1", "--", "sh", "-c", "printf %s \"$AGENT_FLOW_STATE_ROOT\""],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
        )
        assert res_exec_s2.returncode == 0, res_exec_s2.stderr
        assert res_exec_s2.stdout == str(s1.resolve())

        res_start_s2 = harness.run_af_env(
            ["start", "--composition", "core-stage1"],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
            env=_with_outer_disable(),
        )
        assert res_start_s2.returncode == 78, res_start_s2.stdout + res_start_s2.stderr
        assert "state_root_mismatch" in res_start_s2.stderr

        res_cont_s2 = harness.run_af_env(
            ["continue"],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
        )
        assert res_cont_s2.returncode == 78, res_cont_s2.stdout + res_cont_s2.stderr
        assert "state_root_mismatch" in res_cont_s2.stderr

        for args in (["skill", "update", "--all"], ["scope", "init", "--root", str(sroot)]):
            mismatched = harness.run_af_env(args, cwd=repo.path, state_root=s2, home=home, binary=af)
            assert mismatched.returncode == 78, mismatched.stdout + mismatched.stderr
            assert "state_root_mismatch" in mismatched.stderr

        worker_report = tmp_path / "scoped-worker.json"
        worker = harness.popen_af_env(
            ["scope", "exec", "--run", r.run_id, "--role", "worker", "--attempt", "1", "--stdio", "pipe", "--",
             sys.executable, str(Path(__file__).with_name("fake_worker.py")), "--ignore-term", "--setsid-children", "1",
             "--report", str(worker_report)],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
            env={"AF_TEST_DISABLE": "sup_watch"},
        )
        try:
            harness.wait_until(lambda: (worker_report.is_file(), f"worker exit: {worker.poll()}"), timeout_s=10.0)
            pids = json.loads(worker_report.read_text(encoding="utf-8"))["all_pids"]
            assert pids and all(not harness.p1a_members_dead([pid])[0] for pid in pids)

            held = harness.run_af_env(["__test_set_repo_hold", "pause"], cwd=repo.path, state_root=s1, home=home, binary=af)
            assert held.returncode == 0, held.stdout + held.stderr
            held_board = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=s2, home=home, binary=af)
            assert held_board.returncode == 0, held_board.stderr
            held_data = json.loads(held_board.stdout)
            assert held_data["control"]["hold"] == {
                "gen": 1, "mode": "pause", "scope": "repo", "drained": True,
            }
            held_row = next(row for row in held_data["runs"] if row["run"] == r.run_id)
            assert held_row["desired"] == "held"
            assert any(item.startswith("leaf:") for item in held_row["cleanup"]["pending"]), held_row

            held_exec = harness.run_af_env(
                ["scope", "exec", "--run", r.run_id, "--role", "worker", "--attempt", "1", "--", "true"],
                cwd=repo.path, state_root=s2, home=home, binary=af,
            )
            assert held_exec.returncode == 2, held_exec.stdout + held_exec.stderr
            assert "on_hold" in held_exec.stderr
            assert all(not harness.p1a_members_dead([pid])[0] for pid in pids)

            res_abort_s2 = harness.run_af_env(
                ["--project", _repo_id(repo.common), "abort", "--request", req_pin],
                cwd=repo.path,
                state_root=s2,
                home=home,
                binary=af,
                env={"AF_TEST_DISABLE": "guard,sup_watch,timer,sweep"},
            )
            assert res_abort_s2.returncode == 0, res_abort_s2.stderr
            worker.wait(timeout=10.0)
            ok_p1a, why_p1a = harness.p1a_members_dead(pids, sroot / f"run-{r.run_id}")
            assert ok_p1a, why_p1a
        finally:
            cleared = harness.run_af_env(["__test_set_repo_hold", "clear"], cwd=repo.path, state_root=s1, home=home, binary=af)
            if worker.poll() is None:
                harness.run_af_env(["abort", "--request", req_pin], cwd=repo.path, state_root=s1, home=home, binary=af)
                worker.wait(timeout=10.0)
            assert cleared.returncode == 0, cleared.stdout + cleared.stderr

        ok_p1b, why_p1b = harness.p1b_scope_and_cwd_clear(sroot, r.run_id, repo.path)
        assert ok_p1b, why_p1b
        ok_p2, why_p2 = harness.p2_no_residue(repo.common, s1, r.run_id, leader=repo.path)
        assert ok_p2, why_p2
        ok_p3, why_p3 = harness.p3_ledger_aborted(af, repo.path, repo.common, r.run_id, state_root=s1, home=home)
        assert ok_p3, why_p3

        res_doc_s2 = harness.run_af_env(
            ["doctor"],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
        )
        assert res_doc_s2.returncode in (0, 1), res_doc_s2.stderr
        doc_data = json.loads(res_doc_s2.stdout)
        sr_info = doc_data["doctor"]["state_root"]
        assert sr_info["mismatch"] is True
        assert sr_info["resolved"] == str(s2.resolve())
        assert sr_info["pinned"] == str(s1.resolve())

        res_status_s2 = harness.run_af_env(
            ["status", "--board"],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
        )
        assert res_status_s2.returncode == 0, res_status_s2.stderr
        board_s2 = json.loads(res_status_s2.stdout)
        assert board_s2["project"]["state_root"] == str(s1.resolve())
        assert board_s2["control"]["hold"] is None

        res_disabled = harness.run_af_env(
            ["start", "--composition", "core-stage1"],
            cwd=repo.path,
            state_root=s2,
            home=home,
            binary=af,
            env={"AF_TEST_DISABLE": "state_root_pin"},
        )
        assert res_disabled.returncode != 78 or "state_root_mismatch" not in res_disabled.stderr


def test_state_root_verb(tmp_path: Path):
    af = harness.default_af_bin()
    s1 = tmp_path / "explicit_state"
    s1.mkdir(parents=True, exist_ok=True)
    home = tmp_path / "home"

    res_env = harness.run_af_env(
        ["state-root"],
        cwd=tmp_path,
        state_root=s1,
        home=home,
        binary=af,
    )
    assert res_env.returncode == 0, res_env.stderr
    out_env = json.loads(res_env.stdout)
    assert out_env["source"] == "env"
    assert out_env["resolved"] == str(s1.resolve())

    xdg_state = tmp_path / "xdg_state"
    xdg_state.mkdir(parents=True, exist_ok=True)
    res_xdg = harness.run_af_env(
        ["state-root"],
        cwd=tmp_path,
        env={"AGENT_FLOW_STATE_ROOT": None, "XDG_STATE_HOME": str(xdg_state)},
        home=home,
        binary=af,
    )
    assert res_xdg.returncode == 0, res_xdg.stderr
    out_xdg = json.loads(res_xdg.stdout)
    assert out_xdg["source"] == "xdg"
    assert out_xdg["resolved"] == str((xdg_state / "agent-flow").resolve())

    res_home = harness.run_af_env(
        ["state-root"],
        cwd=tmp_path,
        env={"AGENT_FLOW_STATE_ROOT": None, "XDG_STATE_HOME": None},
        home=home,
        binary=af,
    )
    assert res_home.returncode == 0, res_home.stderr
    out_home = json.loads(res_home.stdout)
    assert out_home["source"] == "home"
    assert out_home["resolved"] == str((home / ".local/state/agent-flow").resolve())


def test_cards_latest_request_wins(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    req1 = _req_id()
    req2 = _req_id()

    started1 = harness.run_af_env(
        ["start", "--request-id", req1, "--origin", "card:demo", "--composition", "core-stage1", "--host", "worker-1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert started1.returncode == 0, started1.stderr
    aborted = harness.run_af_env(
        ["abort", "--request", req1],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )

    assert aborted.returncode == 0, aborted.stderr
    started2 = harness.run_af_env(
        ["start", "--request-id", req2, "--origin", "card:demo", "--composition", "core-stage1", "--host", "worker-2"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )

    assert started2.returncode == 0, started2.stderr
    res_board = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_board.returncode == 0, res_board.stderr
    board = json.loads(res_board.stdout)
    cards = board["cards"]
    demo_cards = [c for c in cards if c.get("origin") == "card:demo"]
    assert len(demo_cards) == 1
    assert demo_cards[0]["request_id"] == req2
    assert demo_cards[0]["host"] == "worker-2"
    run_hosts = {r["request_id"]: r["host"] for r in board["runs"] if r["origin"] == "card:demo"}
    assert run_hosts == {req1: "worker-2", req2: "worker-2"}


def test_watch_all_emits_for_each_repo(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"

    repo1 = harness.new_repo(tmp_path / "repo1", binary=af, state_root=state, home=home)
    repo2 = harness.new_repo(tmp_path / "repo2", binary=af, state_root=state, home=home)
    id1 = _repo_id(repo1.common)
    id2 = _repo_id(repo2.common)

    harness.run_af_env(["project", "add"], cwd=repo1.path, state_root=state, home=home, binary=af)
    harness.run_af_env(["project", "add"], cwd=repo2.path, state_root=state, home=home, binary=af)

    proc = harness.popen_af_env(
        ["status", "--all", "--watch", "--events", "--timeout", "10"],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )

    try:
        run1 = harness.start_run(repo1, composition="core-stage1", binary=af, state_root=state, home=home, env=_with_outer_disable())
        run2 = harness.start_run(repo2, composition="core-stage1", binary=af, state_root=state, home=home)
        assert proc.stdout is not None
        events: list[dict] = []
        partial = b""
        deadline = time.monotonic() + 8.0

        def read_until(predicate):
            nonlocal partial
            while not predicate() and time.monotonic() < deadline:
                ready, _, _ = select.select([proc.stdout], [], [], 0.5)
                if ready:
                    data = os.read(proc.stdout.fileno(), 65536)
                    if not data:
                        break
                    *lines, partial = (partial + data).split(b"\n")
                    events.extend(json.loads(line) for line in lines)

        def saw_run(project_id: str, run_id: str) -> bool:
            return any(e["project"] == project_id and e.get("attributes", {}).get("agent_flow.run_id") == run_id for e in events)

        read_until(lambda: saw_run(id1, run1.run_id) and saw_run(id2, run2.run_id))
        assert saw_run(id1, run1.run_id), f"missing project {id1} run in watch events: {events}"
        assert saw_run(id2, run2.run_id), f"missing project {id2} run in watch events: {events}"

        repo3 = harness.new_repo(tmp_path / "repo3", binary=af, state_root=state, home=home)
        id3 = _repo_id(repo3.common)
        interrupted = harness.run_af_env(
            ["project", "add"], cwd=repo3.path, state_root=state, home=home, binary=harness.seam_af_bin(),
            env={"AF_TEST_FAULT": "project.added:fail"},
        )
        assert interrupted.returncode == 1, interrupted.stdout + interrupted.stderr
        assert not (repo3.common / "agent-flow" / "project.json").exists()
        marker = harness.new_repo(tmp_path / "marker", binary=af, state_root=state, home=home, install=False)
        marker_id = _repo_id(marker.common)
        marker_added = harness.run_af_env(["project", "add"], cwd=marker.path, state_root=state, home=home, binary=af)
        assert marker_added.returncode == 0, marker_added.stderr
        read_until(lambda: any(e["project"] == marker_id and e.get("event") == "project.added" for e in events))
        assert any(e["project"] == marker_id and e.get("event") == "project.added" for e in events), events
        assert all(e["project"] != id3 for e in events), events
        added = harness.run_af_env(["project", "add"], cwd=repo3.path, state_root=state, home=home, binary=af)
        assert added.returncode == 0, added.stderr
        assert json.loads(added.stdout)["added"] is False
        run3 = harness.start_run(repo3, composition="core-stage1", binary=af, state_root=state, home=home)
        read_until(lambda: saw_run(id3, run3.run_id))
        assert next(e for e in events if e["project"] == id3)["event"] == "project.added", events
        assert saw_run(id3, run3.run_id), f"missing project {id3} run in watch events: {events}"
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=2)

    corrupted = harness.run_af_env(
        ["status", "--all", "--watch", "--events", "--timeout", "2"],
        cwd=home, state_root=state, home=home, binary=harness.seam_af_bin(),
        env={"AF_TEST_FAULT": "ledger.corrupt_on_read:fail"},
    )
    assert corrupted.returncode == 2, corrupted.stdout + corrupted.stderr
    assert "ledger does not read" in corrupted.stderr
    assert any(run.run_id in corrupted.stderr for run in (run1, run2, run3))


def test_watch_all_emits_batched_registration_and_exits_on_sigint(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    transient = harness.new_repo(tmp_path / "transient", binary=af, state_root=state, home=home, install=False)
    project_id = _repo_id(transient.common)
    harness.start_run(repo)
    proc = harness.popen_af_env(
        ["status", "--all", "--watch", "--events", "--timeout", "10"],
        cwd=home, state_root=state, home=home, binary=af,
    )
    try:
        assert proc.stdout is not None
        events = []
        partial = b""

        def read_until(predicate):
            nonlocal partial
            deadline = time.monotonic() + 5
            while not predicate():
                assert select.select([proc.stdout], [], [], max(0, deadline - time.monotonic()))[0]
                data = os.read(proc.stdout.fileno(), 65536)
                assert data
                *lines, partial = (partial + data).split(b"\n")
                events.extend(json.loads(line) for line in lines)

        read_until(lambda: events)
        proc.send_signal(signal.SIGSTOP)
        assert os.WIFSTOPPED(os.waitpid(proc.pid, os.WUNTRACED)[1])
        for args in (["project", "add"], ["project", "remove", project_id]):
            result = harness.run_af_env(args, cwd=transient.path, state_root=state, home=home, binary=af)
            assert result.returncode == 0, result.stdout + result.stderr
        proc.send_signal(signal.SIGCONT)
        read_until(lambda: any(event.get("event") == "project.removed" for event in events))
        proc.send_signal(signal.SIGINT)
        _, stderr = proc.communicate(timeout=5)
        assert proc.returncode == 0, stderr
        assert [e["event"] for e in events if e["project"] == project_id] == ["project.added", "project.removed"]
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=5)


def test_watch_all_exits_when_reader_closes_stdout(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    read_fd, write_fd = os.pipe()
    try:
        os.close(read_fd)
        proc = harness.popen_af_env(
            ["status", "--all", "--watch", "--events", "--timeout", "10"],
            cwd=home, state_root=state, home=home, binary=af, stdout=write_fd,
        )
    finally:
        os.close(write_fd)
    try:
        _, stderr = proc.communicate(timeout=5)
        assert proc.returncode == 0, stderr
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=5)


def test_watch_all_exits_at_run_end_without_rereading_unchanged_ledgers(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    ended = harness.start_run(repo)
    completed = harness.run_af_env(["abort", "--run", ended.run_id], cwd=repo.path, state_root=state, home=home, binary=af)
    assert completed.returncode == 0, completed.stdout + completed.stderr
    run = harness.start_run(repo)
    fault_log = tmp_path / "watch-reads.log"
    proc = harness.popen_af_env(
        ["status", "--all", "--watch", "--events", "--timeout", "10"],
        cwd=home, state_root=state, home=home, binary=af,
        env={"AF_TEST_FAULT_LOG": str(fault_log)},
    )
    try:
        harness.wait_fault(fault_log, "watch.ledger_read", timeout=5, occurrence=2)
        time.sleep(0.35)
        completed = harness.run_af_env(["abort", "--run", run.run_id], cwd=repo.path, state_root=state, home=home, binary=af)
        assert completed.returncode == 0, completed.stdout + completed.stderr
        stdout, stderr = proc.communicate(timeout=5)
        assert proc.returncode == 0, stderr
        events = [json.loads(line) for line in stdout.splitlines()]
        assert events
        assert all(event["project"] == _repo_id(repo.common) for event in events)
        assert sum(line.startswith("watch.ledger_read ") for line in fault_log.read_text().splitlines()) == 3
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=5)


def test_start_args_roundtrip(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(
        tmp_path / "repo", binary=af, state_root=state, home=home,
        files={"nested/README.md": "nested\n", "project-spec.md": harness.DEFAULT_SPEC},
    )

    req_id = _req_id()
    orig = "card:roundtrip"
    added = harness.run_af_env(["project", "add", str(repo.path / "nested")], cwd=home, state_root=state, home=home, binary=af)
    assert added.returncode == 0, added.stderr
    selector = ["--project", _repo_id(repo.common)]
    res1 = harness.run_af_env(
        [*selector, "start", "--request-id", req_id, "--origin", orig, "--flow", "core-stage1@1", "--reason", "initial",
         "--title", "--all", "--spec", "project-spec.md"],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res1.returncode == 0, res1.stderr

    ctl_lines = (repo.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8").splitlines()
    req_record = next(
        json.loads(line)
        for line in ctl_lines
        if json.loads(line).get("type") == "start.requested"
        and json.loads(line).get("payload", {}).get("request_id") == req_id
    )
    saved_args = req_record["payload"]["start_args"]
    assert "--flow" in saved_args
    assert "--reason" in saved_args
    assert saved_args[saved_args.index("--title") + 1] == "--all"
    assert req_record["payload"]["title"] == "--all"

    res2 = harness.run_af_env(
        ["start", *selector, "--request-id", req_id, "--origin", orig, *saved_args],
        cwd=home,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res2.returncode == 0, res2.stderr
    assert json.loads(res1.stdout.splitlines()[0])["run"] == json.loads(res2.stdout.splitlines()[0])["run"]


def test_start_args_too_large(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    huge_title = "t" * 70000
    res = harness.run_af_env(
        ["start", "--request-id", _req_id(), "--composition", "core-stage1", "--title", huge_title],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "start: start_args exceeds 64 KiB cap" in res.stderr


def test_step_zero_rejects_before_auto_registration(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    runtime = repo.common / "agent-flow"

    def assert_unregistered():
        assert not (state / "control.jsonl").exists()
        assert not (runtime / "control.jsonl").exists()
        assert not (runtime / "project.json").exists()

    for request_args in ([], ["--request-id", _req_id()]):
        refused = harness.run_af_env(
            ["start", "--flow", "nonexistent-k12-flow@1", "--reason", "validate", *request_args],
            cwd=repo.path, state_root=state, home=home, binary=af,
        )
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert json.loads(refused.stdout)["refused"] == "route_not_in_table"
        assert_unregistered()

    state.chmod(0o770)
    refused = subprocess.run(
        [str(af), "start", "--composition", "core-stage1"],
        cwd=repo.path,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C", "HOME": str(home), "AGENT_FLOW_STATE_ROOT": str(state)},
        capture_output=True, text=True, timeout=30, check=False,
    )
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert json.loads(refused.stdout)["refused"] == "state_root"
    assert_unregistered()


def test_refused_request_is_tombstoned(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    req_id = _req_id()
    orig = "card:refused"
    readme = repo.path / "README.md"
    original_readme = readme.read_bytes()
    readme.write_text("dirty\n", encoding="utf-8")
    start_args = ["start", "--request-id", req_id, "--origin", orig, "--composition", "core-stage1"]
    human_env = {"AF_HUMAN_SURFACE": "1"}
    res = harness.run_af_env(
        start_args,
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
        env=human_env,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert "dirty_leader" in res.stderr, res.stderr

    ctl_lines = [json.loads(line) for line in (repo.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    tombstone = next(r for r in ctl_lines if r.get("type") == "start.cancelled" and r.get("payload", {}).get("request_id") == req_id)
    assert tombstone["payload"]["cause"] == "refused:dirty_leader"
    assert tombstone["payload"]["by"] == "human"

    res_board = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_board.returncode == 0
    board = json.loads(res_board.stdout)
    matching_req = next(r for r in board["requests"] if r["request_id"] == req_id)
    assert matching_req["state"] == "cancelled"
    assert matching_req["refused"] == "dirty_leader"

    matching_card = next(c for c in board["cards"] if c["request_id"] == req_id)
    assert matching_card["card_state"] == "CANCELLED"

    res_retry = harness.run_af_env(
        start_args,
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
        env=human_env,
    )
    assert res_retry.returncode == 2, res_retry.stdout
    assert "start_cancelled" in res_retry.stderr

    readme.write_bytes(original_readme)
    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        req_busy = _req_id()
        orig_busy = "card:transientbusy"
        fault_log = tmp_path / "busy.fault.log"
        proc1 = harness.popen_af_env(
            ["start", "--request-id", req_busy, "--origin", orig_busy, "--composition", "core-stage1"],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={
                "AF_TEST_FAULT": "start.before_create_lock:hang",
                "AF_TEST_FAULT_LOG": str(fault_log),
            },
        )
        try:
            harness.wait_fault(fault_log, "start.before_create_lock", timeout=10.0)
            res_busy = harness.run_af_env(
                ["start", "--request-id", req_busy, "--origin", orig_busy, "--composition", "core-stage1"],
                cwd=repo.path,
                state_root=state,
                home=home,
                binary=af,
            )
            assert res_busy.returncode == 3, res_busy.stdout + res_busy.stderr
            assert "busy" in res_busy.stderr, res_busy.stderr

            ctl_lines_busy = [json.loads(line) for line in (repo.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
            assert not any(r.get("type") == "start.cancelled" and r.get("payload", {}).get("request_id") == req_busy for r in ctl_lines_busy)

            res_board_busy = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
            assert res_board_busy.returncode == 0
            board_busy = json.loads(res_board_busy.stdout)
            matching_req_busy = next(r for r in board_busy["requests"] if r["request_id"] == req_busy)
            assert matching_req_busy["state"] == "queued"
            assert matching_req_busy.get("refused") is None
            matching_card_busy = next(c for c in board_busy["cards"] if c["origin"] == orig_busy)
            assert matching_card_busy["card_state"] == "QUEUED"
        finally:
            proc1.kill()
            proc1.wait(timeout=5)
            cleaned = harness.run_af_env(
                ["abort", "--request", req_busy], cwd=repo.path, state_root=state, home=home, binary=af,
            )
            assert cleaned.returncode == 0, cleaned.stdout + cleaned.stderr


def test_originless_permanent_refusal_has_cancelled_card(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    (repo.path / "README.md").write_text("dirty\n", encoding="utf-8")
    req_id = _req_id()
    args = ["start", "--request-id", req_id, "--host", "terminal", "--composition", "core-stage1"]
    refused = harness.run_af_env(args, cwd=repo.path, state_root=state, home=home, binary=af)
    assert refused.returncode == 2 and "dirty_leader" in refused.stderr, refused.stdout + refused.stderr
    for board_args in (["status", "--board"], ["status", "--all", "--board"]):
        status = harness.run_af_env(board_args, cwd=repo.path, state_root=state, home=home, binary=af)
        assert status.returncode == 0, status.stderr
        board = json.loads(status.stdout)
        if "--all" in board_args:
            board = board["projects"][0]["board"]
        assert board["runs"] == []
        assert [(r["request_id"], r["state"], r["refused"]) for r in board["requests"]] == [(req_id, "cancelled", "dirty_leader")]
        assert [(c["request_id"], c["origin"], c["run"], c["host"], c["card_state"]) for c in board["cards"]] == [
            (req_id, None, None, "terminal", "CANCELLED"),
        ]


def test_transient_start_refusals_stay_queued(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    def af_here(args: list[str], fault: str | None = None):
        return harness.run_af_env(args, cwd=repo.path, state_root=state, home=home, binary=af,
                                  env={"AF_TEST_FAULT": fault} if fault else None)

    def assert_queued(args: list[str], request_id: str, reason: str, fault: str | None = None):
        refused = af_here(args, fault)
        assert refused.returncode == 2, refused.stdout + refused.stderr
        assert reason in refused.stderr
        control = (repo.common / "agent-flow" / "control.jsonl").read_text(encoding="utf-8")
        records = [json.loads(line) for line in control.splitlines()]
        assert not any(r["type"] == "start.cancelled" and r["payload"]["request_id"] == request_id for r in records)
        status = af_here(["status", "--board"])
        assert status.returncode == 0, status.stderr
        board = json.loads(status.stdout)
        request = next(r for r in board["requests"] if r["request_id"] == request_id)
        assert request["state"] == "queued" and request["refused"] is None
        card = next(c for c in board["cards"] if c["request_id"] == request_id)
        assert card["card_state"] == "QUEUED"

    req_hold = _req_id()
    hold_args = ["start", "--request-id", req_hold, "--origin", "card:onhold", "--composition", "core-stage1"]
    queued = af_here(hold_args, "start.requested:fail")
    assert queued.returncode != 0, queued.stdout + queued.stderr
    held = af_here(["__test_set_repo_hold", "pause"])
    assert held.returncode == 0, held.stdout + held.stderr
    try:
        assert_queued(hold_args, req_hold, "on_hold")
    finally:
        cleared = af_here(["__test_set_repo_hold", "clear"])
        assert cleared.returncode == 0, cleared.stdout + cleared.stderr

    req_cap = _req_id()
    capacity_args = ["start", "--request-id", req_cap, "--origin", "card:capacity", "--composition", "core-stage1"]
    assert_queued(capacity_args, req_cap, "at_capacity", "start.at_capacity:fail")
    for request_id, args in ((req_hold, hold_args), (req_cap, capacity_args)):
        retried = af_here(args)
        assert retried.returncode == 0, retried.stdout + retried.stderr
        aborted = af_here(["abort", "--request", request_id])
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr


def test_host_claim_changes_card_host(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    orig = "card:hostclaim"
    harness.run_af_env(
        ["start", "--request-id", _req_id(), "--origin", orig, "--composition", "core-stage1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )

    res_claim = harness.run_af_env(
        ["host", "claim", "--origin", orig, "--host", "desktop-worker-1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert res_claim.returncode == 0, res_claim.stderr

    res_board = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_board.returncode == 0
    board = json.loads(res_board.stdout)
    cards = board["cards"]
    card = next(c for c in cards if c["origin"] == orig)
    assert card["host"] == "desktop-worker-1"
    run = next(r for r in board["runs"] if r["origin"] == orig)
    assert run["host"] == card["host"]


def test_no_host_means_no_auto_attach(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    orig = "card:nohost"
    harness.run_af_env(
        ["start", "--request-id", _req_id(), "--origin", orig, "--composition", "core-stage1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )

    res_board = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert res_board.returncode == 0
    cards = json.loads(res_board.stdout)["cards"]
    card = next(c for c in cards if c["origin"] == orig)
    assert card["host"] is None


def test_tools_resolve_captures_real_login_shell_path(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    expected_file = tmp_path / "expected-path"
    shell = pwd.getpwuid(os.getuid()).pw_shell
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C", "HOME": str(home), "AGENT_FLOW_STATE_ROOT": str(state)}
    resolved = harness.run_af_env(["tools", "resolve", "--af", str(af)], cwd=tmp_path, state_root=state, home=home, binary=af)
    assert resolved.returncode in (0, 2), resolved.stdout + resolved.stderr
    expected = subprocess.run(
        [shell, "-lc", f'printf %s "$PATH" > {shlex.quote(str(expected_file))}'],
        cwd=tmp_path, env=env, capture_output=True, text=True, timeout=10, check=False,
    )
    assert expected.returncode == 0, expected.stdout + expected.stderr
    tools_lock = json.loads((state / "tools.lock.json").read_text(encoding="utf-8"))
    assert tools_lock["path_env"] == expected_file.read_text(encoding="utf-8")


def test_path_env_pinned_to_run(tmp_path: Path):
    af = harness.seam_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)

    with harness.scope_root_ctx(binary=af, state_root=state, home=home, repo=repo):
        p1 = f"{str((tmp_path / 'toolchain-p1').resolve())}:/bin:/usr/bin"
        p2 = f"{str((tmp_path / 'toolchain-p2').resolve())}:/bin:/usr/bin"

        res_res1 = harness.run_af_env(
            ["tools", "resolve", "--af", str(af)],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={"PATH": "/usr/bin:/bin", "AF_TEST_LOGIN_SHELL_PATH": p1},
        )
        assert res_res1.returncode in (0, 2), res_res1.stderr

        req1 = _req_id()
        r1 = harness.start_run(repo, request_id=req1, composition="core-stage1", binary=af, state_root=state, home=home)
        assert r1.run_id is not None

        run1_scope = repo.common / "agent-flow" / "runs" / r1.run_id / "scope.json"
        assert run1_scope.is_file()
        assert json.loads(run1_scope.read_text(encoding="utf-8"))["path_env"] == p1

        res_res2 = harness.run_af_env(
            ["tools", "resolve", "--af", str(af)],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={"PATH": "/usr/bin:/bin", "AF_TEST_LOGIN_SHELL_PATH": p2},
        )
        assert res_res2.returncode in (0, 2), res_res2.stderr

        req2 = _req_id()
        r2 = harness.start_run(repo, request_id=req2, composition="core-stage1", binary=af, state_root=state, home=home)
        assert r2.run_id is not None

        run2_scope = repo.common / "agent-flow" / "runs" / r2.run_id / "scope.json"
        assert run2_scope.is_file()
        assert json.loads(run2_scope.read_text(encoding="utf-8"))["path_env"] == p2

        res_exec1 = harness.run_af_env(
            ["scope", "exec", "--run", r1.run_id, "--role", "worker", "--attempt", "1", "--", "sh", "-c", "printf %s \"$PATH\""],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={"PATH": "/usr/bin:/bin"},
        )
        assert res_exec1.returncode == 0, res_exec1.stderr
        expected_p1 = f"{af.resolve().parent}:{p1}"
        assert res_exec1.stdout == expected_p1, f"worker PATH was {res_exec1.stdout!r}, expected {expected_p1!r}"

        res_exec2 = harness.run_af_env(
            ["scope", "exec", "--run", r2.run_id, "--role", "worker", "--attempt", "1", "--", "sh", "-c", "printf %s \"$PATH\""],
            cwd=repo.path,
            state_root=state,
            home=home,
            binary=af,
            env={"PATH": "/usr/bin:/bin"},
        )
        assert res_exec2.returncode == 0, res_exec2.stderr
        expected_p2 = f"{af.resolve().parent}:{p2}"
        assert res_exec2.stdout == expected_p2, f"worker PATH was {res_exec2.stdout!r}, expected {expected_p2!r}"


def test_originless_request_preserves_host(tmp_path: Path):
    af = harness.default_af_bin()
    state = tmp_path / "state"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=state, home=home)
    harness.run_af_env(["project", "add"], cwd=repo.path, state_root=state, home=home, binary=af)
    project_id = _repo_id(repo.common)

    req_id = _req_id()
    started = harness.run_af_env(
        ["start", "--request-id", req_id, "--host", "desktop-originless", "--composition", "core-stage1"],
        cwd=repo.path,
        state_root=state,
        home=home,
        binary=af,
    )
    assert started.returncode == 0, started.stdout + started.stderr
    run_id = json.loads(started.stdout.splitlines()[0])["run"]

    single_res = harness.run_af_env(["status", "--board"], cwd=repo.path, state_root=state, home=home, binary=af)
    assert single_res.returncode == 0, single_res.stderr
    single_board = json.loads(single_res.stdout)

    all_res = harness.run_af_env(["status", "--all", "--board"], cwd=home, state_root=state, home=home, binary=af)
    assert all_res.returncode == 0, all_res.stderr
    all_board = next(p["board"] for p in json.loads(all_res.stdout)["projects"] if p["id"] == project_id)

    for board in (single_board, all_board):
        run_row = next(r for r in board["runs"] if r["run"] == run_id)
        assert run_row["origin"] is None
        assert run_row["host"] == "desktop-originless"
        card = next(c for c in board["cards"] if c["key"] == f"run:{run_id}")
        assert card["origin"] is None
        assert card["run"] == run_id
        assert card["host"] == "desktop-originless"


def test_manual_registry_records_caller_principal(tmp_path: Path):
    af = harness.default_af_bin()
    s1 = tmp_path / "state1"
    s2 = tmp_path / "state2"
    home = tmp_path / "home"
    repo = harness.new_repo(tmp_path / "repo", binary=af, state_root=s1, home=home, install=False)
    project_id = _repo_id(repo.common)

    ci_env = {"AF_HUMAN_SURFACE": None, "CI": "1"}
    human_env = {"AF_HUMAN_SURFACE": "1"}

    assert harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s1, home=home, binary=af, env=ci_env).returncode == 0
    assert harness.run_af_env(["project", "add", "--rebind"], cwd=repo.path, state_root=s2, home=home, binary=af, env=ci_env).returncode == 0
    assert harness.run_af_env(["project", "remove", project_id], cwd=home, state_root=s2, home=home, binary=af, env=ci_env).returncode == 0

    s1_records = [json.loads(line) for line in (s1 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    s2_records = [json.loads(line) for line in (s2 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    assert [r["payload"]["by"] for r in s1_records if r["type"] in ("project.added", "project.removed")] == ["ci", "ci"]
    assert [r["payload"]["by"] for r in s2_records if r["type"] in ("project.added", "project.removed")] == ["ci", "ci"]

    assert harness.run_af_env(["project", "add"], cwd=repo.path, state_root=s2, home=home, binary=af, env=human_env).returncode == 0
    assert harness.run_af_env(["project", "remove", project_id], cwd=home, state_root=s2, home=home, binary=af, env=human_env).returncode == 0

    s2_after = [json.loads(line) for line in (s2 / "control.jsonl").read_text(encoding="utf-8").splitlines()]
    assert [r["payload"]["by"] for r in s2_after if r["type"] in ("project.added", "project.removed")] == ["ci", "ci", "human", "human"]
