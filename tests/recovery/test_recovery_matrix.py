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
import stat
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
    states = re.search(r"상태 3개 `\{([^}]+)\}`", section)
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
    assert len(reasons) == 34 and len(set(reasons)) == 34
    assert set(rm.REASONS) == set(reasons)
    dumped = constants(af_bin, tmp_path)["blocked_reasons"]
    assert dumped == sorted(dumped) and set(dumped) == set(reasons)


def test_every_blocked_reason_is_resume_closed_or_in_the_abort_only_enumeration(af_bin: Path, tmp_path: Path):
    """원장 #87 — 유지 — 설계 §4.3 INV-9·§6 해소 표·§32.x PR 15: 사유 33 각각은 resume-closed(Σ′ 출구) 또는 abort-only 고정 열거의 원소 중 정확히 하나이고, 바이너리의 abort-only 집합 밖 사유는 전부 matrix가 resume-closed로 사전등록한 것이다; 출구 어휘는 닫혀 있고 abort-only의 출구는 `abort`뿐, resume-closed의 출구에는 `abort`가 없다; `timeout`·`cross_repo_scope`·`approval_unavailable`(해소 표에 계열이 없던 셋)도 분류된다."""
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
    """원장 해당 없음 — 설계 §4.3 INV-9 "abort-only 집합이 커지면 guard가 RED"·§32.x PR 15·G44: abort-only = 사유 13 + 조건부 `revision_cap` + 상태 `{git_missing, managed_unknown, runtime_replaced}` — 설계 문단·사전등록 matrix·바이너리 `abort_only`가 같다."""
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
    """원장 해당 없음 — 설계 §19·§32.x PR 15: matrix의 모든 행(사유 33 + 이름 있는 상태)은 실제로 있는 guard 함수를 하나 이상 가리키거나, 1a에 생산자가 없는 이유를 적는다 — guard 이름이 바뀌거나 지워지면 RED; 이름 없던 상태 3종(stale claim·stale `index.lock`·hook silent)과 ledger 손상 종결 마커·`schema_error_cap`·`--clear-stale-lock`·G-P1·G-P10·G-P12·INV-8 공유 입력 행이 있다."""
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


def test_an_unreadable_regular_ledger_is_io_and_resumes_after_env_fix(af_bin: Path, tmp_path: Path):
    """Issue #145: an EACCES regular ledger surfaces as Blocked::Io (`resume_closed` [`env`, `continue`]), not `ledger_corrupt`, and resumes cleanly once readable again."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _base())
    before_row = _status_row(af_bin, repo, run.run)
    raw = run.ledger.read_bytes()
    run.ledger.chmod(0)
    try:
        assert not os.access(run.ledger, os.R_OK), "test requires non-root user so mode 000 denies read"
        row = _status_row(af_bin, repo, run.run)
        assert row["active"] is True, row
        assert row["tail"] is None, row
        assert row["decision"] == {"decision": "blocked", "reason": "io"}, row
        assert row["recovery"]["class"] == rm.RESUME, row
        assert row["recovery"]["exits"] == ["env", "continue"], row
        assert row["recovery"].get("state") != "ledger_corrupt", row
        assert "cannot read ledger" in row["recovery"].get("detail", ""), row

        refused = subprocess.run([str(af_bin), "install", "--ci"], cwd=repo, capture_output=True, text=True,
                                 env=gh.env(repo.parent), timeout=60, check=False)
        assert refused.returncode == 2 and run.run in refused.stderr, refused.stdout + refused.stderr

        aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
        assert aborted.returncode == 1, aborted.stdout + aborted.stderr
        assert "cannot read ledger" in aborted.stderr, aborted.stderr
        assert not (run.ledger.parent / "aborted.json").exists()
    finally:
        run.ledger.chmod(0o600)

    assert run.ledger.read_bytes() == raw
    restored = _status_row(af_bin, repo, run.run)
    assert restored == before_row, restored
    resumed = run.cont()
    assert resumed.returncode == 0, resumed.stdout + resumed.stderr
    cont_body = json.loads(resumed.stdout.splitlines()[0])
    assert cont_body["decision"]["decision"] != "blocked", cont_body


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
        assert alive.returncode == 4, alive.stdout + alive.stderr
        alive_body = json.loads(alive.stdout.splitlines()[0])
        assert alive_body["accepted"] is True and alive_body["run"] == run.run, alive_body
        assert "lock_holder" in alive_body["pending"], alive_body
        assert directory.is_dir() and run.ledger.read_bytes() == original
        assert not (repo / ".git" / "agent-flow" / "archive").exists()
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


# What a ledger name that is not a regular file can be, and the `unreadable` kind the marker names for it.
NON_REGULAR = {"empty_directory": "directory", "directory_with_files": "directory",
               "symlink_to_a_ledger": "symlink", "dangling_symlink": "symlink", "fifo": "fifo"}


def _make_ledger_non_regular(run, outside: Path, kind: str) -> None:
    """Replace the run's `ledger.jsonl` by an object of `kind`. A link points outside `runs/` (`outside`)."""
    original = run.ledger.read_bytes()
    run.ledger.unlink()
    outside.mkdir(parents=True, exist_ok=True)
    if kind == "empty_directory":
        run.ledger.mkdir(mode=0o700)
    elif kind == "directory_with_files":
        run.ledger.mkdir(mode=0o700)
        (run.ledger / "inner.jsonl").write_bytes(original)
        (run.ledger / "sub").mkdir()
        (run.ledger / "sub" / "note").write_text("kept\n")
    elif kind == "symlink_to_a_ledger":
        (outside / "ledger.jsonl").write_bytes(original)  # a valid ledger a followed link would read
        run.ledger.symlink_to(outside / "ledger.jsonl")
    elif kind == "dangling_symlink":
        run.ledger.symlink_to(outside / "missing.jsonl")
    elif kind == "fifo":
        os.mkfifo(run.ledger, 0o600)
    else:
        raise AssertionError(kind)


def _object_state(path: Path):
    """What `path` is, without following it or opening a FIFO: type, inode, and (a directory) its tree or
    (a link) its text and, when it exists, the bytes of what it points at."""
    st = path.lstat()
    if stat.S_ISLNK(st.st_mode):
        target = path.resolve()
        return ("symlink", st.st_ino, os.readlink(path), target.read_bytes() if target.is_file() else None)
    if stat.S_ISDIR(st.st_mode):
        return ("directory", st.st_ino, _tree_bytes(path))
    return ("fifo" if stat.S_ISFIFO(st.st_mode) else "other", st.st_ino)


def _abort_within(af_bin: Path, repo: Path, run: str, seconds: int = 20) -> subprocess.CompletedProcess[str]:
    """`af abort --run` that must not wait (a FIFO ledger must not block it)."""
    return subprocess.run([str(af_bin), "abort", "--run", run], cwd=repo, env=gh.env(repo), capture_output=True,
                          text=True, timeout=seconds, check=False)


def _run_with_a_non_regular_ledger(af_bin: Path, tmp_path: Path, kind: str = "empty_directory"):
    """A fixture run whose `ledger.jsonl` is replaced by an object of `kind`."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _base())
    _make_ledger_non_regular(run, tmp_path / "outside", kind)
    return repo, run


@pytest.mark.parametrize("kind", NON_REGULAR)
def test_a_ledger_path_that_is_not_a_regular_file_has_an_exit_that_works(af_bin: Path, tmp_path: Path, kind: str):
    """원장 해당 없음 — 설계 §4.3 INV-9(모든 장애 상태는 사람이 runtime root 아래 파일을 고치지 않고 나갈 수 있다)·§14.1 ledger 손상 행: `ledger.jsonl` 자리가 빈 디렉터리(정규 파일 아님)인 run은 abort-only이고 그 출구 `abort`가 실제로 동작한다.

    The ledger of a fixture run is replaced by a non-regular object (`kind`: an empty
    directory (0700), a directory with files, a link to a valid ledger outside `runs/`, a
    dangling link, a FIFO). `status`
    lists the run as active with `recovery{abort_only, [abort]}` (the ledger-damage
    row). `continue` refuses (rc != 0) and changes nothing under the run directory.
    `af abort --run` then ends the run (rc 0) with the damaged-ledger terminal
    marker `aborted.json` in the run directory, and `status` no longer lists it
    as active. What else `abort` leaves in the run directory is not asserted here.
    """
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _base())
    directory = run.ledger.parent
    _make_ledger_non_regular(run, tmp_path / "outside", kind)
    before = _tree_bytes(directory)

    row = _status_row(af_bin, repo, run.run)
    assert row["active"] is True, row
    assert row["recovery"] is not None, row
    assert {k: row["recovery"][k] for k in ("class", "exits")} == {"class": rm.ABORT, "exits": ["abort"]}, row
    assert _tree_bytes(directory) == before
    cont = run.cont()
    assert cont.returncode > 0, cont.stdout + cont.stderr
    assert _tree_bytes(directory) == before, (cont.stdout, cont.stderr)
    aborted = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert aborted.returncode == 0, (
        f"status names `abort` as the exit ({row['recovery']}) but `af abort --run` fails: "
        f"rc={aborted.returncode} stdout={aborted.stdout!r} stderr={aborted.stderr!r}")
    # the damaged-ledger terminal marker (§14.1): the run directory stays and names its end
    assert directory.is_dir() and (directory / "aborted.json").is_file(), sorted(p.name for p in directory.iterdir())
    after = gh.af(af_bin, repo, "status")
    assert after.returncode == 0, after.stderr
    listed = {r["run"]: r for r in json.loads(after.stdout.splitlines()[0])["runs"]}
    assert run.run not in listed or (listed[run.run]["active"] is False and listed[run.run]["recovery"] is None), \
        listed.get(run.run)


@pytest.mark.parametrize("kind", NON_REGULAR)
def test_aborting_a_run_whose_ledger_is_not_a_regular_file_twice_keeps_the_first_marker(af_bin: Path, tmp_path: Path,
                                                                                         kind: str):
    """원장 해당 없음 — 설계 §14.1 ledger 손상 종결 마커(정규 파일 아닌 ledger 항목): 두 번째 `abort`도 rc 0이고 `already_aborted`이며 `aborted.json`은 바이트 그대로다(멱등) — 어느 쪽도 ledger 자리를 건드리지 않는다(INV-6).

    Aborting the same run twice: both calls exit 0, the second reports
    `already_aborted`, and the marker bytes do not change.
    """
    repo, run = _run_with_a_non_regular_ledger(af_bin, tmp_path, kind)
    marker_path = run.ledger.parent / "aborted.json"
    object_before = _object_state(run.ledger)
    first = _abort_within(af_bin, repo, run.run)
    assert first.returncode == 0, first.stdout + first.stderr
    assert json.loads(first.stdout.splitlines()[0])["action"] == "marker_written"
    marker = marker_path.read_bytes()
    tree = _tree_bytes(run.ledger.parent)
    second = _abort_within(af_bin, repo, run.run)
    assert second.returncode == 0, second.stdout + second.stderr
    assert json.loads(second.stdout.splitlines()[0])["action"] == "already_aborted"
    assert marker_path.read_bytes() == marker
    assert _tree_bytes(run.ledger.parent) == tree
    assert _object_state(run.ledger) == object_before


@pytest.mark.parametrize("kind", NON_REGULAR)
def test_a_marker_for_a_ledger_that_is_not_a_regular_file_ends_the_run_everywhere(af_bin: Path, tmp_path: Path,
                                                                                   kind: str):
    """원장 해당 없음 — 설계 §14.1 ledger 손상 종결 마커: 마커가 있으면 `status`는 그 run을 활성·복구 후보로 보이지 않고 `continue`는 거절하며 run 디렉터리에 아무것도 쓰지 않는다 — install도 같은 종결 판정을 쓴다.

    After the marker exists `status` shows the run neither active nor with a
    recovery, `continue` refuses and the run directory is byte-identical.
    """
    repo, run = _run_with_a_non_regular_ledger(af_bin, tmp_path, kind)
    aborted = _abort_within(af_bin, repo, run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    tree = _tree_bytes(run.ledger.parent)
    row = _status_row(af_bin, repo, run.run)
    assert row["active"] is False and row["recovery"] is None, row
    cont = run.cont()
    assert cont.returncode > 0, cont.stdout + cont.stderr
    assert _tree_bytes(run.ledger.parent) == tree, (cont.stdout, cont.stderr)
    installed = subprocess.run([str(af_bin), "install", "--ci"], cwd=repo, capture_output=True, text=True,
                               env=gh.env(repo.parent), timeout=60, check=False)
    assert installed.returncode == 0, installed.stdout + installed.stderr


@pytest.mark.parametrize("kind", NON_REGULAR)
def test_abort_of_a_ledger_that_is_not_a_regular_file_says_it_did_not_confirm_the_workers(af_bin: Path,
                                                                                          tmp_path: Path, kind: str):
    """원장 해당 없음 — 설계 §14.1 ledger 손상 종결 마커: 정규 파일 아닌 ledger 항목의 `abort` 출력은 기존 필드(`run`·`action`·`appended`·`claim_released`·`archive`)에 `workers: "unknown"`을 더하고 마커는 `last_valid_hash`·`archive`·`sealed`가 null, `unreadable`이 그 항목의 종류(`directory|symlink|fifo|socket|device`)다 — 복사·봉인·이동은 없고 링크는 따라가지 않는다.

    stdout's first line stays one JSON object; stderr names the unconfirmed worker
    exit. The marker carries no hash, archive or seal and names the kind of the
    ledger entry, and `abort` created no `ledger.corrupt.jsonl` and no archive
    directory. A link is not followed (what it points at is unchanged); a FIFO
    does not make `abort` wait.
    """
    repo, run = _run_with_a_non_regular_ledger(af_bin, tmp_path, kind)
    directory = run.ledger.parent
    claim = _claim(repo, run.run)
    before = {p.name for p in directory.iterdir()}
    object_before = _object_state(run.ledger)
    aborted = _abort_within(af_bin, repo, run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    assert not claim.exists()
    body = json.loads(aborted.stdout.splitlines()[0])
    assert body == {"run": run.run, "action": "marker_written", "appended": [], "claim_released": True,
                    "workers": "unknown", "archive": None}, body
    assert "worker" in aborted.stderr and "not confirmed" in aborted.stderr, aborted.stderr
    marker = json.loads((directory / "aborted.json").read_text())
    ts = marker.pop("ts")
    assert isinstance(ts, str) and ts
    assert marker == {"run": run.run, "last_valid_hash": None, "valid_records": 0, "kind": "corrupt", "corrupt": True,
                      "archive": None, "sealed": None, "unreadable": NON_REGULAR[kind]}, marker
    # besides the marker only abort's own lock/intent protocol files may appear (CONTRACTS.md §2.3)
    assert {p.name for p in directory.iterdir()} - before <= {
        "aborted.json",
        "abort.intent",
        "commit.gate",
        "ledger.lock",
        "ledger.lock.anchor",
    }
    assert not (directory / "ledger.corrupt.jsonl").exists() and not (directory / "archive").exists()
    assert _object_state(run.ledger) == object_before
    assert not (repo / ".git" / "agent-flow" / "archive").exists()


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


def test_abort_of_a_ledger_that_is_not_a_regular_file_removes_only_the_verify_dirs_whose_owner_ended(
        af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1 ledger 손상 종결 마커(정규 파일 아닌 ledger 항목)·v2.10.13 verify 디렉터리 정리: 기록이 없어 누가 돌았는지 알 수 없으므로 `abort`는 소유 프로세스가 끝난 verify 디렉터리만 지우고 살아 있는 소유자의 것은 남긴다 — 소유자가 끝난 뒤 다시 부른 `abort`가 남은 것과 빈 run 루트를 지운다.

    The run's verify directories live under the state root. One owned by a live
    process survives the first abort; the second abort (after the owner ended)
    removes it together with the then-empty run root.
    """
    repo, run = _run_with_a_non_regular_ledger(af_bin, tmp_path)
    root = repo / ".local" / "state" / "agent-flow" / "verify" / "unknown" / run.run
    gone = subprocess.Popen(["/bin/true"])
    gone.wait()
    live = subprocess.Popen(["/bin/sleep", "60"])
    try:
        for name, owner in (("ended", f"{gone.pid}:1"), ("running", f"{live.pid}:{_start_time(live.pid)}")):
            (root / name / "ctl").mkdir(parents=True)
            (root / name / "ctl" / "owner").write_text(owner)
        first = gh.af(af_bin, repo, "abort", "--run", run.run)
        assert first.returncode == 0, first.stdout + first.stderr
        assert sorted(p.name for p in root.iterdir()) == ["running"]
    finally:
        live.kill()
        live.wait()
    second = gh.af(af_bin, repo, "abort", "--run", run.run)
    assert second.returncode == 0, second.stdout + second.stderr
    assert json.loads(second.stdout.splitlines()[0])["action"] == "already_aborted"
    assert not root.exists()


def test_abort_of_a_ledger_that_is_not_a_regular_file_ends_a_live_reviewer_before_its_receipt_goes(
        af_bin: Path, tmp_path: Path):
    """원장 #244·#246 — 유지(INV-4: reviewer는 종료를 확인한 뒤에야 그 PID 영수증이 지워진다 — "reviewer 종료 → sweep" 순서) — 설계 §14.1 ledger 손상 종결 마커(정규 파일 아닌 ledger 항목)·v2.10.13 verify 디렉터리 정리: owner(`continue`)는 죽었지만 reviewer 프로세스가 살아 있는 job 디렉터리는 `abort`가 그 reviewer 세션을 끝낸 뒤에 지우고, 출력은 `reviewers: "ended"`를 더한다 — 영수증만 지워 reviewer를 최대 1800 s 방치하지 않는다.

    A verify job directory under the state root whose owner process is gone but
    whose recorded reviewer (a session leader holding a PID receipt) still runs.
    `abort` ends that reviewer, removes the job directory and the empty run root and
    reports `reviewers: "ended"`. Without a reviewer receipt the field is absent.
    """
    repo, run = _run_with_a_non_regular_ledger(af_bin, tmp_path)
    root = repo / ".local" / "state" / "agent-flow" / "verify" / "unknown" / run.run
    gone = subprocess.Popen(["/bin/true"])
    gone.wait()
    reviewer = subprocess.Popen(["/bin/sleep", "600"], start_new_session=True)
    try:
        (root / "review-3" / "ctl").mkdir(parents=True)
        (root / "review-3" / "ctl" / "owner").write_text(f"{gone.pid}:1")
        receipt = root / "review-3" / "ctl" / "reviewer-claude"
        receipt.write_text(f"{reviewer.pid}:{_start_time(reviewer.pid)}")
        (root / "plain").mkdir()  # a dead job without any reviewer
        (root / "plain" / "note").write_text("x")
        assert reviewer.poll() is None
        aborted = _abort_within(af_bin, repo, run.run)
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        body = json.loads(aborted.stdout.splitlines()[0])
        assert body["reviewers"] == "ended", body
        assert body["workers"] == "unknown" and body["action"] == "marker_written", body
        # the reviewer is gone (reaped here: a killed child is a zombie until waited for) before the receipt is
        assert reviewer.wait(timeout=20) == -9
        assert not root.exists(), sorted(p.name for p in root.iterdir())
    finally:
        if reviewer.poll() is None:
            reviewer.kill()
            reviewer.wait()


def _run_with_a_replaced_lock(af_bin: Path, tmp_path: Path, kind: str):
    """The fixture run of the replaced-lock guard, its ledger replaced by an object of `kind`."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, _base())
    directory = run.ledger.parent
    lf.make_lock(directory)
    (directory / "ledger.lock").unlink()
    (directory / "ledger.lock").write_bytes(b"")  # another inode under the lock name
    _make_ledger_non_regular(run, tmp_path / "outside", kind)
    return repo, run, directory


@pytest.mark.parametrize("kind", NON_REGULAR)
def test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_is_archived_without_a_worker_check(
        af_bin: Path, tmp_path: Path, kind: str):
    """원장 #140 — 유지(교체된 lock은 믿지 않는다 — 쓰기 0; 링크는 따라가지 않는다) — 설계 G44·§14.1 `runtime_replaced` 행·§32.x PR 15: lock이 교체된 run의 `ledger.jsonl`이 정규 파일이 아니면(디렉터리·링크·FIFO) 읽을 기록이 없어 worker 종료를 확인할 수 없다 — `abort`는 rc 1이 아니라 worker 확인 없이 run 디렉터리를 `archive/replaced/<run>-<n>/`로 옮기고(항목 자체가 그대로 — 링크의 대상은 불변) claim을 해제하며 출력에 `workers: "unknown"`과 stderr 안내를 남긴다; 두 번째 `abort`는 정규 ledger의 같은 경로와 같다(run도 claim도 없으니 rc 2 `no such run`, 아무것도 바뀌지 않음).

    The archived run directory holds the same ledger object it had (same type
    and inode; a link is the link, not its target). The second `abort` finds
    neither run directory nor claim — the answer the regular-ledger path gives —
    and changes nothing.
    """
    repo, run, directory = _run_with_a_replaced_lock(af_bin, tmp_path, kind)
    claim = _claim(repo, run.run)
    object_before = _object_state(run.ledger)
    row = _status_row(af_bin, repo, run.run)
    assert row["recovery"] == {"class": rm.ABORT, "exits": ["abort"], "state": "runtime_replaced"}, row
    aborted = _abort_within(af_bin, repo, run.run)
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    body = json.loads(aborted.stdout.splitlines()[0])
    archived = repo / ".git" / "agent-flow" / "archive" / "replaced" / f"{run.run}-1"
    assert body == {"run": run.run, "action": "replaced_archived", "appended": [], "claim_released": True,
                    "archive": str(archived), "workers": "unknown"}, body
    assert "worker" in aborted.stderr and "not confirmed" in aborted.stderr, aborted.stderr
    assert not directory.exists() and not claim.exists()
    assert _object_state(archived / "ledger.jsonl") == object_before
    assert (archived / "secret").is_file()  # the whole run directory moved
    listed = json.loads(gh.af(af_bin, repo, "status").stdout.splitlines()[0])["runs"]
    assert run.run not in [r["run"] for r in listed]
    again = _abort_within(af_bin, repo, run.run)
    assert again.returncode == 2 and "no such run" in again.stderr, again.stdout + again.stderr
    assert _object_state(archived / "ledger.jsonl") == object_before
    assert not (repo / ".git" / "agent-flow" / "archive" / "replaced" / f"{run.run}-2").exists()


def _verify_run_root(repo: Path, run: str) -> Path:
    return repo / ".local" / "state" / "agent-flow" / "verify" / "unknown" / run


def _reviewer_receipt(root: Path, reviewer: subprocess.Popen, owner_pid: int) -> Path:
    """A verify job whose owner is gone and whose reviewer receipt names `reviewer`."""
    (root / "review-3" / "ctl").mkdir(parents=True)
    (root / "review-3" / "ctl" / "owner").write_text(f"{owner_pid}:1")
    receipt = root / "review-3" / "ctl" / "reviewer-claude"
    receipt.write_text(f"{reviewer.pid}:{_start_time(reviewer.pid)}")
    return receipt


def test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_ends_a_live_reviewer_before_the_run_moves(
        af_bin: Path, tmp_path: Path):
    """원장 #140·#244 — 유지(교체된 lock은 믿지 않는다; INV-4: reviewer 종료 확인 → sweep) — 설계 G44·§14.1 `runtime_replaced` 행: lock이 교체되고 ledger 항목이 정규 파일이 아닌 run의 `abort`는 run 디렉터리를 옮기기 **전에** 살아 있는 reviewer 세션을 끝내고, 끝을 확인하면 옮겨 claim을 해제하고 verify 디렉터리를 지우며 출력에 `workers: "unknown"`·`reviewers: "ended"`를 더한다.

    A verify job whose owner is gone but whose reviewer (a session leader with a
    PID receipt) still runs: the reviewer is gone, the run directory is archived,
    the claim is released and the verify directories are removed.
    """
    repo, run, directory = _run_with_a_replaced_lock(af_bin, tmp_path, "empty_directory")
    claim = _claim(repo, run.run)
    root = _verify_run_root(repo, run.run)
    gone = subprocess.Popen(["/bin/true"])
    gone.wait()
    reviewer = subprocess.Popen(["/bin/sleep", "600"], start_new_session=True)
    try:
        _reviewer_receipt(root, reviewer, gone.pid)
        aborted = _abort_within(af_bin, repo, run.run)
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        body = json.loads(aborted.stdout.splitlines()[0])
        archived = repo / ".git" / "agent-flow" / "archive" / "replaced" / f"{run.run}-1"
        assert body == {"run": run.run, "action": "replaced_archived", "appended": [], "claim_released": True,
                        "archive": str(archived), "workers": "unknown", "reviewers": "ended"}, body
        assert reviewer.wait(timeout=20) == -9  # ended (and reaped here) before the receipt went
        assert not directory.exists() and not claim.exists() and archived.is_dir()
        assert not root.exists(), sorted(p.name for p in root.iterdir())
    finally:
        if reviewer.poll() is None:
            reviewer.kill()
            reviewer.wait()


def test_a_replaced_run_lock_with_a_ledger_that_is_not_a_regular_file_keeps_the_run_when_a_reviewer_cannot_be_ended(
        af_bin: Path, tmp_path: Path):
    """원장 #140·#244 — 유지(INV-4·INV-9: 환경 조치 뒤 같은 명령으로 전진 — 되돌릴 수 없는 이동 전에 reviewer 종료를 확인한다) — 설계 G44·§14.1 `runtime_replaced` 행: 교체된 lock + 정규 파일 아닌 ledger의 `abort`에서 reviewer의 끝을 확인하지 못하면(영수증이 세션 리더가 아닌 살아 있는 프로세스를 가리킴) rc 2이고 run 디렉터리·claim·PID 영수증을 그대로 둔다; stderr가 그 프로세스를 끝내고(환경 조치) `af abort --run <run>`을 다시 부르라고 말한다. 프로세스를 끝낸 뒤 같은 `abort`가 rc 0으로 옮긴다 — 출구가 막히지 않는다.

    The receipt names a live process that leads neither a session nor a process
    group, so the reviewer-ending step cannot confirm its end (it waits its
    allowance out). Nothing moves; after the test ends the process, the same
    `abort` archives the run and sweeps the verify directories.
    """
    repo, run, directory = _run_with_a_replaced_lock(af_bin, tmp_path, "empty_directory")
    claim = _claim(repo, run.run)
    root = _verify_run_root(repo, run.run)
    object_before = _object_state(run.ledger)
    gone = subprocess.Popen(["/bin/true"])
    gone.wait()
    reviewer = subprocess.Popen(["/bin/sleep", "600"])  # in this test's own session and group
    try:
        receipt = _reviewer_receipt(root, reviewer, gone.pid)
        receipt_before = receipt.read_text()
        first = _abort_within(af_bin, repo, run.run, seconds=60)
        assert first.returncode == 4, first.stdout + first.stderr
        first_body = json.loads(first.stdout.splitlines()[0])
        assert first_body["accepted"] is True and first_body["run"] == run.run, first_body
        assert "verify_dir" in first_body["pending"], first_body
        assert reviewer.poll() is None
        assert directory.is_dir() and claim.is_file() and _object_state(run.ledger) == object_before
        assert receipt.read_text() == receipt_before
        assert not (repo / ".git" / "agent-flow" / "archive").exists()
        reviewer.kill()
        reviewer.wait()
        second = _abort_within(af_bin, repo, run.run)
        assert second.returncode == 0, second.stdout + second.stderr
        body = json.loads(second.stdout.splitlines()[0])
        archived = repo / ".git" / "agent-flow" / "archive" / "replaced" / f"{run.run}-1"
        assert body["action"] == "replaced_archived" and body["claim_released"] is True, body
        assert body["workers"] == "unknown" and body["reviewers"] == "ended", body
        assert not directory.exists() and not claim.exists() and _object_state(archived / "ledger.jsonl") == object_before
        assert not root.exists(), sorted(p.name for p in root.iterdir())
    finally:
        if reviewer.poll() is None:
            reviewer.kill()
            reviewer.wait()


def test_a_replaced_run_lock_with_a_regular_ledger_that_cannot_be_read_still_fails(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1 `runtime_replaced` 행: worker 확인 없이 옮기는 분기는 ledger 항목이 정규 파일이 아닌 경우만이다 — 정규 파일인데 읽을 수 없는 ledger(권한 0)는 rc 1이고 아무것도 옮기지 않는다.

    The ledger is a regular file with mode 000 (skipped when the process can read it
    anyway, e.g. root): `abort` exits 1 and the run directory stays where it is.
    """
    repo, run, directory = _run_with_a_replaced_lock(af_bin, tmp_path, "empty_directory")
    run.ledger.rmdir()
    run.ledger.write_bytes(b"{}\n")
    run.ledger.chmod(0)
    try:
        if os.access(run.ledger, os.R_OK):
            pytest.skip("the ledger is readable despite mode 000 (privileged user)")
        aborted = _abort_within(af_bin, repo, run.run)
        assert aborted.returncode == 4, aborted.stdout + aborted.stderr
        body = json.loads(aborted.stdout.splitlines()[0])
        assert body["accepted"] is True and body["run"] == run.run, body
        assert "ledger_unreadable" in body["pending"], body
        assert directory.is_dir() and not (repo / ".git" / "agent-flow" / "archive").exists()
    finally:
        run.ledger.chmod(0o600)
