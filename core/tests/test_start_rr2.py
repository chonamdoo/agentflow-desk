"""PR 9 third review guards (design v2.10.11 §32.11 "3차 리뷰"; Opus C1·C2, Codex 1–5).

Fault seams (design §19 T3, `AF_TEST_START_FAULT=<step>`): `kill_after_spec`
dies right after an adopting start wrote its SPEC, `kill_after_run_dir` right
after the run directory exists (no genesis yet), `fail_before_claim_slow`
fails after the genesis like `fail_before_claim` and holds the run lock for a
while before undoing.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
import time
from pathlib import Path

import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}


def _journals(rp) -> list[Path]:
    directory = rp.common / "agent-flow" / "starts"
    return sorted(directory.glob("*.json")) if directory.exists() else []


def _interrupted(rp) -> list[dict]:
    return sh.report(sh.af(rp, "status"))["interrupted_starts"]


def _forge(rp, run: str, payload: dict) -> None:
    directory = rp.common / "agent-flow" / "starts"
    directory.mkdir(parents=True, exist_ok=True)
    (directory / f"{run}.json").write_text(json.dumps({"run": run, **payload}))


# --- A / C1 / Codex 1: other processes never delete ------------------------------------------


def test_a_forged_reuse_journal_deletes_no_spec_of_another_run_or_of_the_user(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(남의 것은 지우지 않음) — 설계 §6 v2.10.11 3차 리뷰·INV-8: 다른 프로세스는 중단 journal을 보고만 한다 — 위조 reuse journal 뒤 무관한 `start`·`abort --run`도 다른 run의 int ws·사용자 checkout의 `spec.md`를 바이트 그대로 둔다(C1·Codex 1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    owner, _ = sh.ok_start(rp, "--spec", str(spec))
    theirs = sh.ws_of(owner) / ".agent-flow" / "spec.md"
    mine = ih.linked_worktree(rp.leader, tmp_path / "mywt", "mywt")
    (mine / ".agent-flow").mkdir()
    own = mine / ".agent-flow" / "spec.md"
    own.write_text("- U1: written by hand (verify: manual)\n")
    forged = {}
    for n, target in enumerate((theirs, own), start=1):
        run = f"01a18000-0000-7000-8000-00000000000{n}"
        forged[run] = target
        _forge(rp, run, {"ws_name": f"int-{run}", "ws": str(target.parent.parent), "branch": "refs/heads/x",
                         "base": rp.git("rev-parse", "HEAD"), "reuse": True, "agent_flow_dir": True,
                         "spec_digest": hashlib.sha256(target.read_bytes()).hexdigest()})
    before = {p: p.read_bytes() for p in (theirs, own)}
    sh.ok_start(rp)
    assert {p: p.read_bytes() for p in (theirs, own)} == before
    rows = {r["run"]: r for r in _interrupted(rp)}
    assert set(rows) == set(forged)
    assert all("af abort --run" in r["recovery"] for r in rows.values())
    for run in forged:
        assert sh.af(rp, "abort", "--run", run).returncode == 0
    # Another run's int ws: the journal is damaged, nothing is touched.
    assert theirs.read_bytes() == before[theirs]
    # A plain checkout: `abort` never deletes — at most it moves the matching
    # SPEC aside (격리 개정), bytes intact.
    [mine_run] = [r for r, t in forged.items() if t == own]
    aside = own.parent / f"spec.aborted-{mine_run}.md"
    assert (own if own.exists() else aside).read_bytes() == before[own]
    assert _journals(rp) == []


def test_another_start_leaves_an_interrupted_start_to_abort(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지 — 설계 §6·§14.1 v2.10.11 3차 리뷰: 다른 `start`는 중단 start를 되돌리지 않는다(보고만) — orphan은 `abort --run`이 지운다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2)
    [row] = _interrupted(rp)
    sh.ok_start(rp)
    assert row["ws"] in sh.residue(rp)["worktrees"]
    assert [r["run"] for r in _interrupted(rp)] == [row["run"]]


def _no_rm_hint(body) -> None:
    text = body if isinstance(body, str) else json.dumps(body)
    assert not re.search(r"(^|[\s`'\"])rm\s", text), text


def test_abort_quarantines_the_spec_of_an_adopted_checkout_and_start_spec_works_again(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지 — 설계 §6·§14.1 v2.10.11 격리 개정·INV-9: 중단된 채택 start의 자기 SPEC(생성 후 digest 일치)은 `abort --run`이 dir-fd rename으로 `.agent-flow/spec.aborted-<run>.md`에 격리 — 그 checkout의 다음 `start --spec`이 통과하고 `rm` 안내는 없다(C1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "feature", "feature")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    killed = sh.start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt,
                      extra_env={"AF_TEST_START_FAULT": "kill_after_spec"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [row] = _interrupted(rp)
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    quarantined = wt / ".agent-flow" / f"spec.aborted-{row['run']}.md"
    assert not (wt / ".agent-flow" / "spec.md").exists()
    assert quarantined.read_text() == sh.SPEC
    assert str(quarantined) in json.dumps(sh.report(closed))
    _no_rm_hint(sh.report(closed))
    assert _interrupted(rp) == []
    sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)


def test_an_interrupted_start_that_replaced_a_committed_spec_is_undone_as_its_own(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §6(개정 2027-01-02, agentflow-desk#5168): 새 int ws의 커밋된 spec을 `--spec`으로 바꾼 뒤 중단된 start는 자기 것이라 `abort --run`이 ws를 지운다; 사용자가 그 뒤 고친 spec은 격리한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.write(rp.leader / sh.SPEC_PATH, "- S1: the first work (verify: manual)\n")
    sh.commit_all(rp, "the first run's spec")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    for edited in (False, True):
        killed = sh.start(rp, "--spec", str(spec), extra_env={"AF_TEST_START_FAULT": "kill_after_spec"})
        assert killed.returncode not in (0, 1, 2), killed.returncode
        [row] = _interrupted(rp)
        ws = Path(row["ws"])
        assert (ws / sh.SPEC_PATH).read_text() == sh.SPEC
        if edited:
            (ws / sh.SPEC_PATH).write_text("- S9: the user's own (verify: manual)\n")
        assert sh.af(rp, "abort", "--run", row["run"]).returncode == 0
        assert not ws.exists()
        aside = ws.parent / ".aborted"
        assert (aside.exists() and bool(list(aside.iterdir()))) is edited


def test_a_committed_spec_symlink_is_never_replaced(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6·INV-3: 새 int ws라도 커밋된 `.agent-flow/spec.md`가 symlink면 교체하지 않고 거부한다; 가리키는 파일은 바이트 불변, 잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    outside = sh.write(tmp_path / "outside.md", "kept\n")
    (rp.leader / ".agent-flow").mkdir(exist_ok=True)
    (rp.leader / sh.SPEC_PATH).symlink_to(outside)
    rp.git("add", "-f", "--", sh.SPEC_PATH)
    sh.commit_all(rp, "a linked spec")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    before = sh.residue(rp)
    assert sh.start(rp, "--spec", str(spec)).returncode in (1, 2)
    assert sh.residue(rp) == before and outside.read_text() == "kept\n"


def test_an_edited_spec_is_kept_and_start_spec_names_a_product_way_forward(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지 — 설계 §6 v2.10.11 격리 개정: 사용자가 고친 SPEC(digest 불일치)은 그대로 두고, 그 checkout의 `start --spec`은 `rm` 없이 제품 경로를 안내한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "feature", "feature")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    killed = sh.start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt,
                      extra_env={"AF_TEST_START_FAULT": "kill_after_spec"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [row] = _interrupted(rp)
    edited = sh.SPEC + "- S9: added by the user (verify: manual)\n"
    (wt / ".agent-flow" / "spec.md").write_text(edited)
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert (wt / ".agent-flow" / "spec.md").read_text() == edited
    _no_rm_hint(sh.report(closed))
    again = sh.start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)
    assert again.returncode in (1, 2)
    _no_rm_hint(again.stdout + again.stderr)
    assert "without `--spec`" in again.stdout + again.stderr


def test_abort_quarantines_an_unregistered_central_ws_dir(af_bin: Path, tmp_path: Path):
    """원장 #91·#126 — 유지(작업 보존) — 설계 §6·§14.1 v2.10.11 격리 개정·INV-9: 등록이 없는 비어 있지 않은 자기 central ws 디렉터리는 `<central>/.aborted/<run>-<n>/`로 rename 격리 — 삭제·`rm` 안내 없음."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2)
    [row] = _interrupted(rp)
    ws = Path(row["ws"])
    (ws / ".git").unlink()
    rp.git("worktree", "prune")
    (ws / "notes.txt").write_text("user work\n")
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert not ws.exists()
    [moved] = list((ws.parent / ".aborted").iterdir())
    assert moved.name.startswith(f"{row['run']}-") and (moved / "notes.txt").read_text() == "user work\n"
    assert str(moved) in json.dumps(sh.report(closed))
    _no_rm_hint(sh.report(closed))
    assert _interrupted(rp) == []


# --- Codex 2: the failing start undoes under the run lock -------------------------------------


def test_the_failing_start_undoes_its_run_while_holding_the_run_lock(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §6 v2.10.11 3차 리뷰·INV-6: genesis 뒤 실패한 start의 되돌림은 run lock을 쥔 채 — 그 사이 `continue`는 append하지 못하고, 끝나면 잔류 0(Codex 2)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    runs = lf.run_dir(rp.common, "x").parent
    start = subprocess.Popen([str(rp.binary), "start", "--composition", "core-stage1"], cwd=rp.leader,
                             env=ih.env(rp.home, {"AF_TEST_START_FAULT": "fail_before_claim_slow"}),
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    deadline = time.monotonic() + 30
    ledger = None
    while time.monotonic() < deadline and ledger is None:
        found = list(runs.glob("*/ledger.jsonl")) if runs.exists() else []
        ledger = found[0] if found else None
        time.sleep(0.02)
    assert ledger is not None
    raced = sh.af(rp, "continue", "--run", ledger.parent.name)
    out, err = start.communicate(timeout=60)
    assert start.returncode == 1, out + err
    assert raced.returncode != 0, raced.stdout
    assert sh.residue(rp) == before


# --- Codex 3, Codex 4: abort closes every pre-genesis state, keeps what it cannot prove -------


def test_abort_keeps_an_orphan_whose_registration_cannot_be_read(af_bin: Path, tmp_path: Path):
    """원장 #91·#126 — 유지(관측 실패를 삭제로 강등하지 않음) — 설계 §6 v2.10.11 3차 리뷰: orphan ws의 등록을 판정할 수 없으면 보존·보고(Codex 3)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2)
    [row] = _interrupted(rp)
    ws = Path(row["ws"])
    (ws / ".git").write_text("gitdir: /nonexistent\n")
    (ws / "notes.txt").write_text("user work\n")
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    assert (ws / "notes.txt").read_text() == "user work\n"
    assert str(ws) in json.dumps(sh.report(closed)["left"])


def test_abort_closes_a_start_killed_after_its_run_dir_before_genesis(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §6·§14.1 v2.10.11 3차 리뷰·INV-9: run 디렉터리만 있고 genesis 전에 죽은 start도 `abort --run`이 닫는다(Codex 4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_run_dir"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    [row] = _interrupted(rp)
    assert row["run"] in sh.residue(rp)["runs"]
    closed = sh.af(rp, "abort", "--run", row["run"])
    assert closed.returncode == 0, closed.stdout + closed.stderr
    after = sh.residue(rp)
    assert {k: after[k] for k in ("runs", "claims", "worktrees", "branches")} == \
        {k: before[k] for k in ("runs", "claims", "worktrees", "branches")}
    assert _interrupted(rp) == []


# --- C2 / Codex 5: repo-id restore counts active runs only --------------------------------------------


def test_a_lost_repo_id_is_restored_from_the_active_run_not_reissued(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지(registration identity 불변) — 설계 §3 v2.10.11 3차 리뷰: `repo-id` 파일이 없어도 활성 run이 기록한 id가 있으면 그 값 — 새 id를 발급하지 않는다(Codex 5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    a, _ = sh.ok_start(rp)
    recorded = sh.one(rp, a["run"], "run.created")["repo_id"]
    (rp.common / "agent-flow" / "repo-id").unlink()
    b, _ = sh.ok_start(rp)
    assert sh.one(rp, b["run"], "run.created")["repo_id"] == recorded
    assert sh.ws_of(b).parent.name == recorded


def test_disagreeing_active_runs_block_start_until_they_are_aborted(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지 — 설계 §3 v2.10.11 3차 리뷰·INV-9: 활성 run의 기록이 갈리면 `start` rc 2 — 갈린 run들의 `abort`(손상 ledger 포함)가 해소하고, 끝난 run의 기록은 세지 않는다(C2)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    ids = ["01a18000-0000-7000-8000-0000000000a1", "01a18000-0000-7000-8000-0000000000b2"]
    runs = [lf.run_id(31), lf.run_id(32)]
    for run, repo_id in zip(runs, ids):
        records = lf.base_run()
        records[0] = lf.run_created(repo_id=repo_id)
        lf.write_run(rp.common, run, records)
    damaged = sh.ledger_path(rp, runs[1])
    damaged.write_bytes(damaged.read_bytes()[:-10])
    (rp.common / "agent-flow" / "repo-id").write_text("garbage\n")
    assert sh.refused(sh.start(rp))["refused"] == "repo_id"
    for run in runs:
        result = sh.af(rp, "abort", "--run", run)
        assert result.returncode == 0, result.stdout + result.stderr
    sh.ok_start(rp)
