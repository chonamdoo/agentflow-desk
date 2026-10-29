"""Recovery matrix v0 guards (design §4.3 INV-9, §6 해소 규칙 표, §14.1, §19, §32.x PR 15).

``recovery_matrix`` is the pre-registered table. The coverage guards hold
it against the design (the §6 reason enumeration and the §32.x PR 15
abort-only enumeration) and against the binary (``af boundary
--dump-constants``: ``blocked_reasons``, ``abort_only``). The state guards
build fixture runs whose ledger facts produce a state, read ``af status``
(``runs[].recovery{class, exits, state?}`` — display, never a Decision
input) and take the pre-registered exit.

Output contract read here: ``af status`` prints one JSON object whose
``runs[]`` rows carry ``run``, ``active``, ``decision`` and ``recovery``;
``af continue --run`` prints ``{run, decision, appended, …}``; ``af abort
--run`` prints ``{run, action, …}``. Nothing here imports the
implementation.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import graph_helpers as gh
import guard_index
import ledger_fixture as lf
import recovery_matrix as rm

REPO = Path(__file__).resolve().parents[2]
DESIGN = REPO / "docs" / "design" / "agent-flow-v2-design.md"


def _design() -> str:
    return DESIGN.read_text(encoding="utf-8")


def design_reasons() -> list[str]:
    """The §6 enumeration `budget|budget_unknown|…|ci_repair_cap(6)` (annotations dropped)."""
    m = re.search(r"`blocked` 사유 집합\(r2·§10 개정 포함\): `([^`]+)`", _design())
    assert m, "the §6 blocked reason enumeration is not found"
    return [re.sub(r"\(.*\)$", "", name) for name in m.group(1).split("|")]


def design_abort_only() -> tuple[set[str], set[str], set[str]]:
    """(reasons, conditional, states) of the §32.x PR 15 abort-only enumeration."""
    section = _design().split("### 32.x — PR 15(`feat/1-multi-work-recovery`) 구현 확정", 1)[1]
    reasons = re.search(r"사유 13개 `\{([^}]+)\}`", section)
    conditional = re.search(r"조건부 1개 `([a-z_]+)`", section)
    states = re.search(r"상태 2개 `\{([^}]+)\}`", section)
    assert reasons and conditional and states
    split = lambda text: {re.sub(r"\(.*\)$", "", x.strip()) for x in text.split(",")}  # noqa: E731
    return split(reasons.group(1)), {conditional.group(1)}, split(states.group(1))


def constants(af_bin: Path, tmp_path: Path) -> dict:
    result = subprocess.run([str(af_bin), "boundary", "--dump-constants"], cwd=tmp_path, capture_output=True,
                            text=True, env={"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "LC_ALL": "C"},
                            timeout=30, check=False)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


# --- coverage (the enumerations) -------------------------------------------------------

def test_recovery_matrix_covers_every_blocked_reason_of_the_design_and_the_binary(af_bin: Path, tmp_path: Path):
    """원장 #87 — 유지(복구 명령은 모든 blocked 상태에서 통과 — 그 "모든"의 전수성) — 설계 §19 recovery matrix·§32.x PR 15 커버리지 guard: matrix 사유 행 집합 == §6 열거(33, §35 `decision_cap`) == 바이너리 `blocked_reasons` — 사유가 하나 늘거나 빠지면 RED."""
    reasons = design_reasons()
    assert len(reasons) == 33 and len(set(reasons)) == 33
    assert set(rm.REASONS) == set(reasons)
    dumped = constants(af_bin, tmp_path)["blocked_reasons"]
    assert dumped == sorted(dumped) and set(dumped) == set(reasons)


def test_every_blocked_reason_is_resume_closed_or_in_the_abort_only_enumeration(af_bin: Path, tmp_path: Path):
    """원장 #87 — 유지 — 설계 §4.3 INV-9·§6 해소 표·§32.x PR 15: 사유 32 각각은 resume-closed(Σ′ 출구) 또는 abort-only 고정 열거의 원소 중 정확히 하나이고, 바이너리의 abort-only 집합 밖 사유는 전부 matrix가 resume-closed로 사전등록한 것이다; 출구 어휘는 닫혀 있고 abort-only의 출구는 `abort`뿐, resume-closed의 출구에는 `abort`가 없다; `timeout`·`cross_repo_scope`·`approval_unavailable`(해소 표에 계열이 없던 셋)도 분류된다."""
    words = {"continue", "approve", "git", "override", "env", "abort"}
    dumped = constants(af_bin, tmp_path)["abort_only"]
    binary_abort = set(dumped["reasons"])
    for reason, entry in rm.REASONS.items():
        assert entry["class"] in (rm.RESUME, rm.ABORT), reason
        assert set(entry["exits"]) <= words and entry["exits"], reason
        if entry["class"] == rm.ABORT:
            assert entry["exits"] == ["abort"], reason
            assert reason in rm.ABORT_ONLY_REASONS and reason in binary_abort, reason
        else:
            assert "abort" not in entry["exits"], reason
            assert reason not in binary_abort, reason
            assert reason not in rm.ABORT_ONLY_REASONS or reason in rm.ABORT_ONLY_CONDITIONAL, reason
    for reason in ("timeout", "cross_repo_scope", "approval_unavailable"):
        assert reason in rm.REASONS
    assert rm.REASONS["timeout"]["class"] == rm.ABORT
    assert rm.REASONS["cross_repo_scope"]["class"] == rm.REASONS["approval_unavailable"]["class"] == rm.RESUME
    # `revision_cap` is the one conditional member (acks left → approve).
    assert dumped["conditional"] == rm.ABORT_ONLY_CONDITIONAL
    assert rm.REASONS["revision_cap"]["exits"] == ["approve"]


def test_abort_only_set_equals_the_fixed_enumeration(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-9 "abort-only 집합이 커지면 guard가 RED"·§32.x PR 15·G44: abort-only = 사유 13 + 조건부 `revision_cap` + 상태 `{git_missing, runtime_replaced}` — 설계 문단·사전등록 matrix·바이너리 `abort_only`가 같다."""
    reasons, conditional, states = design_abort_only()
    assert reasons == rm.ABORT_ONLY_REASONS and len(reasons) == 13
    assert conditional == set(rm.ABORT_ONLY_CONDITIONAL)
    assert states == rm.ABORT_ONLY_STATES
    dumped = constants(af_bin, tmp_path)["abort_only"]
    assert set(dumped["reasons"]) == reasons and dumped["reasons"] == sorted(dumped["reasons"])
    assert set(dumped["conditional"]) == conditional
    assert set(dumped["states"]) == states
    matrix_abort = {r for r, e in rm.REASONS.items() if e["class"] == rm.ABORT}
    assert matrix_abort == reasons
    assert {s for s, e in rm.STATES.items() if e["class"] == rm.ABORT} >= states


def test_every_matrix_row_names_existing_guards_or_why_1a_has_none():
    """원장 해당 없음 — 설계 §19·§32.x PR 15: matrix의 모든 행(사유 32 + 이름 있는 상태)은 실제로 있는 guard 함수를 하나 이상 가리키거나, 1a에 생산자가 없는 이유를 적는다 — guard 이름이 바뀌거나 지워지면 RED; 이름 없던 상태 3종(stale claim·stale `index.lock`·hook silent)과 ledger 손상 종결 마커·`schema_error_cap`·`--clear-stale-lock`·G-P1·G-P10·G-P12·INV-8 공유 입력 행이 있다."""
    for name, entry in {**rm.REASONS, **rm.STATES}.items():
        if entry["producer"] is None:
            assert entry["guards"], name
        else:
            assert not entry["guards"] and entry["producer"].strip(), name
        assert guard_index.missing(entry["guards"]) == [], name
    for state in ("stale_claim", "stale_index_lock", "hook_silent", "ledger_corrupt_marker", "provider_exhausted",
                  "flaky_verify", "verify_error", "stale_run", "shared_staging_and_journal", "controller_killed",
                  "provider_retry_generation", "runtime_replaced"):
        assert state in rm.STATES, state
    assert "schema_error_cap" in rm.REASONS and "render_overflow" in rm.REASONS


# --- states built from ledger facts ----------------------------------------------------

def _base(**policy) -> list[dict]:
    return lf.base_run(**policy)


def _ws_absent() -> list[dict]:
    allocated = lf.rec("ws.allocated", {"ws": "int-1", "kind": "integration", "path": "/nonexistent/int-1",
                                        "branch": "refs/heads/int-1", "base_oid": lf.SHA_A,
                                        "host_registrations": None})
    return [allocated, lf.rec("ws.observed", {"ws": "int-1", "state": "absent", "identity": ""})]


def _schema_ahead() -> list[dict]:
    newer = lf.rec("task.ready", {}, task="t1")
    newer["schema"] = 2
    return [*_base(), newer]


STATE_FIXTURES = {
    # name: (records, the reason the Decision names, exhausted?)
    "bundle_invalid": ([lf.run_created()], "bundle_invalid"),
    "claim_missing": ([*_base(), *_ws_absent()], "claim_missing"),
    "graph_fuel": (_base(max_node_invocations=1), "graph_fuel"),
    "schema_ahead": (_schema_ahead(), "schema_ahead"),
    "drift_unmeasured": ([*_base(), lf.rec("leader.unmeasured", {"reason": "git_failed"})], "drift_unmeasured"),
    "io": ([*_base(), lf.rec("bundle.observed", {"state": "unreadable", "digest": None})], "io"),
    "provider_unavailable": ([*_base(), lf.provider_error("c1")], "provider_unavailable"),
    "provider_exhausted": ([*_base(), *[lf.provider_error(f"c{i}") for i in range(4)]], "provider_unavailable"),
}


def _status_row(af_bin: Path, repo: Path, run: str) -> dict:
    result = gh.af(af_bin, repo, "status", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr
    rows = {r["run"]: r for r in json.loads(result.stdout.splitlines()[0])["runs"]}
    return rows[run]


def _expected(name: str, reason: str) -> dict:
    if name == "provider_exhausted":
        return {"class": rm.RESUME, "exits": rm.EXHAUSTED_PROVIDER_EXITS}
    entry = rm.REASONS[reason]
    return {"class": entry["class"], "exits": entry["exits"]}


@pytest.mark.parametrize("name", sorted(STATE_FIXTURES))
def test_status_reports_the_preregistered_recovery_class_and_exits(af_bin: Path, tmp_path: Path, name: str):
    """원장 #87 — 유지(어떤 blocked 상태도 이름 없는 상태가 아니다) — 설계 §32.x PR 15: ledger fact로 만든 상태마다 `status`의 run 행이 그 Decision의 사유와 사전등록 matrix의 `recovery{class, exits}`를 보인다(쓰기 0) — 소진된 `provider_unavailable`의 출구는 `override, continue`, 소진 전은 `continue`."""
    records, reason = STATE_FIXTURES[name]
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, records)
    before = run.ledger.read_bytes()
    row = _status_row(af_bin, repo, run.run)
    assert row["decision"]["reason"] == reason, row
    recovery = row["recovery"]
    assert {k: recovery[k] for k in ("class", "exits")} == _expected(name, reason), recovery
    assert run.ledger.read_bytes() == before


ABORT_ONLY_FIXTURES = sorted(n for n, (_, reason) in STATE_FIXTURES.items() if reason in rm.ABORT_ONLY_REASONS)


@pytest.mark.parametrize("name", ABORT_ONLY_FIXTURES)
def test_abort_only_states_never_advance_and_abort_ends_them(af_bin: Path, tmp_path: Path, name: str):
    """원장 #87 — 유지(복구 명령 `abort`는 통과한다) — 설계 §4.3 INV-9 abort-only 층: `continue`는 같은 사유에 머물고 전진(`edge.taken`·`run.done`)을 만들지 않으며, `abort`가 run을 끝낸다 — 그 뒤 `status`는 그 run을 비활성·`recovery: null`로 보인다(사람 파일 조작 0)."""
    records, reason = STATE_FIXTURES[name]
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, records)
    for _ in range(2):
        result = run.cont()
        assert result.returncode == 2, result.stdout + result.stderr
        assert json.loads(result.stdout.splitlines()[0])["decision"]["reason"] == reason
    if name != "schema_ahead":
        assert not {"edge.taken", "run.done"} & set(run.types()[len(records):])
    aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    row = _status_row(af_bin, repo, run.run)
    assert row["active"] is False and row["recovery"] is None, row


def test_a_damaged_ledger_ends_with_its_terminal_marker_everywhere(af_bin: Path, tmp_path: Path):
    """원장 #216 — 유지(run 중 install 차단은 durable 판정 — 손상 ∧ 마커 없음만 활성) — 설계 §14.1 ledger 손상 행·§32.x PR 15 종결 마커: 손상 ledger는 `status.recovery = {abort_only, [abort], state: ledger_corrupt}`; `abort`가 ledger를 고치지 않고 `aborted.json{last_valid_hash}`를 쓰면 install·`status`(비활성·`recovery: null`)·`continue`(기록 0)가 같은 종결 판정을 쓰고 두 번째 `abort`는 `already_aborted`."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _base())
    sealed = lf.read_records(run.ledger)
    run.ledger.write_bytes(run.ledger.read_bytes()[:-15])
    damaged = run.ledger.read_bytes()
    row = _status_row(af_bin, repo, run.run)
    assert row["active"] is True
    assert row["recovery"] == {"class": rm.ABORT, "exits": ["abort"], "state": "ledger_corrupt"}, row
    refused = subprocess.run([str(af_bin), "install", "--ci"], cwd=repo, capture_output=True, text=True,
                             env=gh.env(repo.parent), timeout=60, check=False)
    assert refused.returncode == 2 and run.run in refused.stderr
    aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert aborted.returncode == 0 and json.loads(aborted.stdout)["action"] == "marker_written"
    marker = json.loads((run.ledger.parent / "aborted.json").read_text())
    assert marker["last_valid_hash"] == sealed[-2]["hash"]
    assert run.ledger.read_bytes() == damaged  # INV-6: never modified
    row = _status_row(af_bin, repo, run.run)
    assert row["active"] is False and row["recovery"] is None, row
    cont = run.cont()
    assert json.loads(cont.stdout.splitlines()[0])["appended"] == []
    assert run.ledger.read_bytes() == damaged
    installed = subprocess.run([str(af_bin), "install", "--ci"], cwd=repo, capture_output=True, text=True,
                               env=gh.env(repo.parent), timeout=60, check=False)
    assert installed.returncode == 0, installed.stdout + installed.stderr
    again = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert json.loads(again.stdout)["action"] == "already_aborted"
    assert json.loads((run.ledger.parent / "aborted.json").read_text()) == marker


def _start_time(pid: int) -> int:
    stat = Path(f"/proc/{pid}/stat").read_text()
    return int(stat.rsplit(")", 1)[1].split()[19])


def test_a_replaced_run_lock_is_abort_only_and_abort_archives_the_run(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지(교체된 lock은 믿지 않는다 — 쓰기 0) — 설계 G44·§32.x PR 15: lock 이름과 anchor가 다른 inode이면 `status`가 lock 없이 `recovery{abort_only, [abort], state: runtime_replaced}`를 보이고 `continue`는 rc 1·쓰기 0; `abort`는 ledger에 기록된 spawned worker가 살아 있는 동안 rc 2(환경 조치 안내)·이동 0, 끝난 뒤 run 디렉터리를 `<common>/agent-flow/archive/replaced/<run>-<n>/`로 옮겨(내용 보존) 끝낸다 — 사람의 파일 조작 0."""
    repo = gh.repo(af_bin, tmp_path)
    worker = subprocess.Popen(["/bin/sleep", "60"])
    try:
        spawned = lf.rec("worker.started", {"kind": "spawned", "pid": worker.pid,
                                            "start_time": _start_time(worker.pid), "pgid": worker.pid},
                         task="t1", attempt=1)
        run = gh.Run(af_bin, repo, 1, [*_base(), spawned])
        directory = run.ledger.parent
        lf.make_lock(directory)
        (directory / "ledger.lock").unlink()
        (directory / "ledger.lock").write_bytes(b"")  # another inode under the lock name
        original = run.ledger.read_bytes()
        row = _status_row(af_bin, repo, run.run)
        assert row["recovery"] == {"class": rm.ABORT, "exits": ["abort"], "state": "runtime_replaced"}, row
        cont = run.cont()
        assert cont.returncode == 1 and run.ledger.read_bytes() == original
        alive = gh.af(af_bin, repo, "abort", "--run", run.run)
        assert alive.returncode == 2 and str(worker.pid) in alive.stderr, alive.stdout + alive.stderr
        assert directory.is_dir() and run.ledger.read_bytes() == original
    finally:
        worker.kill()
        worker.wait()
    aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    body = json.loads(aborted.stdout)
    assert body["action"] == "replaced_archived"
    archived = repo / ".git" / "agent-flow" / "archive" / "replaced" / f"{run.run}-1"
    assert not directory.exists()
    assert (archived / "ledger.jsonl").read_bytes() == original
    listed = json.loads(gh.af(af_bin, repo, "status").stdout.splitlines()[0])["runs"]
    assert run.run not in [r["run"] for r in listed]


def _claim(repo: Path, run: str) -> Path:
    """The run's claim as `start` publishes it (only its presence is read here)."""
    directory = repo / ".agent-flow" / "runs" / run
    directory.mkdir(parents=True, exist_ok=True)
    claim = directory / "active"
    claim.write_text(json.dumps({"schema": 1, "run": run}) + "\n")
    return claim


def _swap_for_a_link(path: Path, moved: Path) -> None:
    os.rename(path, moved)
    path.symlink_to(moved, target_is_directory=True)


def _tree_bytes(root: Path) -> dict:
    out = {}
    for p in sorted(root.rglob("*")):
        key = str(p.relative_to(root))
        out[key] = ("link", os.readlink(p)) if p.is_symlink() else p.read_bytes() if p.is_file() else "dir"
    return out


SWAPPED = {"run": lambda common, run: common / "agent-flow" / "runs" / run,
           "runs": lambda common, run: common / "agent-flow" / "runs",
           "root": lambda common, run: common / "agent-flow"}
ARCHIVED = {"run": lambda common, run: common / "agent-flow" / "archive" / "replaced" / f"{run}-1",
            "runs": lambda common, run: common / "agent-flow" / "archive" / "replaced" / "runs-1",
            "root": lambda common, run: common / "agent-flow.replaced-1"}


def _replaced(row: dict, swapped: Path) -> None:
    assert row["active"] is True and row["tail"] is None and row["decision"] is None, row
    recovery = row["recovery"]
    assert {k: recovery[k] for k in ("class", "exits", "state")} == {
        "class": rm.ABORT, "exits": ["abort"], "state": "runtime_replaced"}, row
    assert str(swapped) in recovery["detail"] and "symbolic link" in recovery["detail"], recovery
    assert f"af abort --run {row['run']}" in recovery["detail"], recovery


@pytest.mark.parametrize("scope", ["run", "runs", "root"])
def test_a_run_path_swapped_for_a_symlink_is_abort_only_and_abort_archives_the_link(af_bin: Path, tmp_path: Path,
                                                                                    scope: str):
    """원장 #140 — 유지(부모 경로 결속 — 교체 시 fail-closed, 링크를 따르지 않음) — 설계 G44·§4.3 INV-9·§32.x `fix/1a-runtime-replaced-symlink`: run 디렉터리·`runs/`·runtime root가 symlink이면 `status --run`이 링크 뒤를 읽지 않고 그 run 행에 `recovery{abort_only, [abort], state: runtime_replaced, detail}`을 보이고, `continue`는 rc 1·쓰기 0, `abort`는 링크 객체 자체를 archive로 옮겨(대상 바이트 불변) claim을 해제하고 rc 0 — 사람의 파일 조작 0."""
    repo = gh.repo(af_bin, tmp_path)
    common = repo / ".git"
    run = gh.Run(af_bin, repo, 1, _base())
    claim = _claim(repo, run.run)
    swapped = SWAPPED[scope](common, run.run)
    moved = tmp_path / "moved"
    _swap_for_a_link(swapped, moved)
    before = _tree_bytes(moved)

    _replaced(_status_row(af_bin, repo, run.run), swapped)
    cont = run.cont()
    assert cont.returncode == 1 and cont.stdout == "", cont.stdout + cont.stderr
    assert "runtime_replaced" in cont.stderr and f"af abort --run {run.run}" in cont.stderr, cont.stderr
    assert _tree_bytes(moved) == before

    aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    body = json.loads(aborted.stdout)
    archive = ARCHIVED[scope](common, run.run)
    assert body["action"] == "replaced_archived" and body["claim_released"] is True, body
    assert body["archive"] == str(archive) and body["link_target"] == str(moved), body
    assert archive.is_symlink() and os.readlink(archive) == str(moved)
    assert not os.path.lexists(swapped) and not claim.exists()
    assert _tree_bytes(moved) == before  # the link was never followed
    if scope == "root":
        assert "af install" in body["hint"], body
    listed = gh.af(af_bin, repo, "status")
    assert listed.returncode == 0, listed.stderr
    assert run.run not in [r["run"] for r in json.loads(listed.stdout.splitlines()[0])["runs"]]


@pytest.mark.parametrize("scope", ["runs", "root"])
def test_a_shared_runtime_link_is_archived_only_by_the_last_claimed_runs_abort(af_bin: Path, tmp_path: Path,
                                                                              scope: str):
    """원장 해당 없음 — 설계 §4.3 INV-8·INV-9·§32.x `fix/1a-runtime-replaced-symlink`: 모든 run이 공유하는 `runs/`·runtime root 링크는 claim이 남은 다른 run이 있는 동안 abort가 자기 claim만 해제하고(`replaced_released`, 다른 run은 그대로 `runtime_replaced`) 링크를 두며, 마지막 claim의 abort가 링크 객체를 옮긴다(`replaced_archived`)."""
    repo = gh.repo(af_bin, tmp_path)
    common = repo / ".git"
    a, b = gh.Run(af_bin, repo, 1, _base()), gh.Run(af_bin, repo, 2, _base())
    claims = {r.run: _claim(repo, r.run) for r in (a, b)}
    swapped = SWAPPED[scope](common, a.run)
    moved = tmp_path / "moved"
    _swap_for_a_link(swapped, moved)
    before = _tree_bytes(moved)
    for r in (a, b):
        _replaced(_status_row(af_bin, repo, r.run), swapped)

    first = gh.af(af_bin, repo, "abort", "--run", a.run)
    assert first.returncode == 0, first.stdout + first.stderr
    body = json.loads(first.stdout)
    assert body["action"] == "replaced_released" and body["claim_released"] is True, body
    assert swapped.is_symlink() and not claims[a.run].exists() and claims[b.run].exists()
    _replaced(_status_row(af_bin, repo, b.run), swapped)
    listed = json.loads(gh.af(af_bin, repo, "status").stdout.splitlines()[0])["runs"]
    assert [r["run"] for r in listed] == [b.run]

    second = gh.af(af_bin, repo, "abort", "--run", b.run)
    assert second.returncode == 0, second.stdout + second.stderr
    body = json.loads(second.stdout)
    assert body["action"] == "replaced_archived" and body["archive"] == str(ARCHIVED[scope](common, b.run)), body
    assert not os.path.lexists(swapped) and not claims[b.run].exists()
    assert _tree_bytes(moved) == before


# --- INV-8: shared inputs outside the run ----------------------------------------------

def test_shared_staging_and_journal_changes_never_change_a_pinned_runs_decision(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-8 공유 입력·§32.x PR 15: 다른 run·run 밖 사건 — skills·stacks staging append와 손상, `skills.journal.jsonl`·다른 start journal 잔존, 다른 run의 `render_overflow` blocked — 은 이 run의 `replay` Decision·`status` Decision·`continue` 결과(기록 0)와 자기 ws 쓰기 허용·tripwire를 바꾸지 않는다(`start`가 읽은 바이트만 pin)."""
    rp = bh.setup_repo(af_bin, tmp_path)
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)

    def judgement() -> tuple:
        replay = bh.af(rp, "replay", "--run", a.run, cwd=a.path)
        status = json.loads(bh.af(rp, "status", "--run", a.run, cwd=a.path).stdout.splitlines()[0])
        row = {r["run"]: r for r in status["runs"]}[a.run]
        return (json.loads(replay.stdout)["final"], row["decision"], row["recovery"],
                bh.allowed(rp, bh.pre_write(a.path / "ok.py", a.path)),
                bh.tripwire(rp, "ls", a.path).returncode)

    settled = bh.af(rp, "continue", "--run", a.run, cwd=a.path)
    assert settled.returncode in (0, 2), settled.stderr
    before = judgement()
    ledger_before = (lf.run_dir(rp.common, a.run) / "ledger.jsonl").read_bytes()
    root = rp.common / "agent-flow"
    (root / "skills-staging.json").write_bytes(b"{\"schema\": 1, \"entries\": [garbage\n")
    (root / "stacks-staging.json").write_bytes(b"\x00not json\n")
    (root / "skills.journal.jsonl").write_bytes(b"{\"seq\": 1}\n{torn")
    (root / "starts").mkdir(exist_ok=True)
    (root / "starts" / f"{lf.run_id(7)}.json").write_bytes(b"{\"run\": \"x\"")
    other = lf.run_id(9)
    lf.write_run(rp.common, other, [*lf.base_run(),
                                    lf.run_blocked("render_overflow", sections=["P3"], est_tokens=9000, max=8000)])
    assert judgement() == before
    again = bh.af(rp, "continue", "--run", a.run, cwd=a.path)
    assert json.loads(again.stdout.splitlines()[0])["decision"] == json.loads(settled.stdout.splitlines()[0])["decision"]
    assert json.loads(again.stdout.splitlines()[0])["appended"] == []
    assert (lf.run_dir(rp.common, a.run) / "ledger.jsonl").read_bytes() == ledger_before


def design_wait_states() -> list[str]:
    """The §6 `wait.on` enumeration `{spec_delta_pending, …}`."""
    m = re.search(r"`wait\.on`은 닫힌 enum `\{([^}]+)\}`", _design())
    assert m, "the §6 wait.on enumeration is not found"
    return [x.strip() for x in m.group(1).split(",")]


def test_recovery_matrix_covers_wait_states(af_bin: Path, tmp_path: Path):
    """원장 #87 — 유지(이름 없는 상태 없음) — 설계 §6 `wait.on`·§35 8(리뷰 H4): matrix의 wait 상태 행 == §6 `wait.on` 열거 == 바이너리 `wait_states` — 사람을 기다리는 상태(`spec_delta_pending`·`user_decision_pending`)와 `handoff_pending`은 출구와 실제 guard를 가진다."""
    states = design_wait_states()
    assert set(rm.WAIT_STATES) == set(states) and len(states) == 5
    assert set(constants(af_bin, tmp_path)["wait_states"]) == set(states)
    for name, entry in rm.WAIT_STATES.items():
        if entry["producer"] is None:
            assert entry["guards"], name
        assert guard_index.missing(entry["guards"]) == [], name
    assert "abort" in rm.WAIT_STATES["user_decision_pending"]["exits"]
