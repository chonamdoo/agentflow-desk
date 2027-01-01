"""`policy.leader_ff: never | on_done` with M ≥ 2 runs (design §7.4, §32.x `feat/1b-multi` 3;
R13 D-M6; INV-3 "DONE 후 단일 ff").

`on_done` fast-forwards the leader branch to the done sha under the run's ledger lock with an
old-OID CAS (`update-ref <b> <sha> <base>`), only while the leader is still at the run's
`integration_base_oid` and the range carries no other run's commits; otherwise the run records
`leader_ff.skipped{reason}` and is DONE all the same. The default is `never`.

Nothing here imports the implementation.
"""

from __future__ import annotations

import threading
from pathlib import Path

import boundary_helpers as bh
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

TEAM_ON_DONE = "schema: 1\npolicy_envelope:\n  leader_ff: on_done\n"


def _setup(af_bin: Path, tmp_path: Path, *, team: str | None = TEAM_ON_DONE,
           extra: dict | None = None) -> tuple[bh.Repo, dict]:
    files = dict(extra or {})
    if team is not None:
        files[".agent-flow/team.yaml"] = team
    rp, body, _ = rh.setup(af_bin, tmp_path, extra_files=files)
    return rp, body


def _second(rp: bh.Repo) -> dict:
    # A different spec: two runs committing the same tree in the same second
    # would share the spec commit (one oid), i.e. carry each other's commit.
    spec = sh.write(rp.tmp / "spec-b.md", rh.SPEC.replace("adds a flag", "adds a second flag"))
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    return body


def _env(tmp_path: Path) -> dict:
    return {**rh.config(tmp_path, {}), "AF_TEST_CLAUDE_MANAGED_SETTINGS": str(tmp_path / "no-managed.json")}


def _types(rp: bh.Repo, body: dict) -> list[str]:
    return [r["type"] for r in vh.records(rp, body)]


def _skipped(rp: bh.Repo, body: dict) -> list[str]:
    return [r["payload"]["reason"] for r in vh.records(rp, body) if r["type"] == "leader_ff.skipped"]


def _head(rp: bh.Repo) -> str:
    return rp.git("rev-parse", "refs/heads/main")


def test_leader_ff_with_two_runs_is_atomic_or_skipped(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(leader 전진은 같은 브랜치의 기록된 ff뿐 — HEAD 완화 3조건) · #225 — 유지(`on_done` 기본 off) — 설계 §7.4·§32.x `feat/1b-multi` 3·§19 1b guard(D-M6): 같은 base의 두 run이 `on_done`이면 leader를 움직이는 것은 정확히 하나(순차: 나중 run은 `leader_moved`; 동시: CAS가 하나만 통과) — 어느 쪽이든 run은 DONE, `leader_ff.skipped`는 `run.done` 바로 앞이고 int 브랜치는 남는다."""
    rp, a = _setup(af_bin, tmp_path / "seq")
    b = _second(rp)
    base = _head(rp)
    sha_a, result = rh.to_review(rp, a, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert sh.report(result)["observed"]["leader_ff"] == "fast_forwarded"
    assert _head(rp) == sha_a and _skipped(rp, a) == []
    assert _types(rp, a)[-1] == "run.done"
    # The leader index and working tree followed the ref; nothing is left dirty.
    assert (rp.leader / "flag.txt").read_text() == "x\n"
    assert rp.git("status", "--porcelain", "--untracked-files=no").strip() == ""
    assert "agent-flow: leader_ff" in rp.git("reflog", "-1", "--format=%gs", "refs/heads/main")
    assert rp.git("merge-base", "--is-ancestor", base, sha_a) == ""
    sha_b, result = rh.to_review(rp, b, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert _skipped(rp, b) == ["leader_moved"] and _types(rp, b)[-2:] == ["leader_ff.skipped", "run.done"]
    assert _head(rp) == sha_a
    assert rp.git("rev-parse", f"refs/heads/int-{b['run']}") == sha_b

    # Concurrent ends: one CAS wins.
    rp2, a2 = _setup(af_bin, tmp_path / "par")
    b2 = _second(rp2)
    shas = {vh.work(rp2, body, {"flag.txt": f"{body['run']}\n"}): body for body in (a2, b2)}
    out: dict = {}

    def end(body: dict) -> None:
        out[body["run"]] = vh.cont(rp2, body, extra_env=_env(tmp_path))

    threads = [threading.Thread(target=end, args=(body,)) for body in (a2, b2)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    for body in (a2, b2):
        assert vh.decision(out[body["run"]]) == {"decision": "done"}, out[body["run"]].stdout
        assert _types(rp2, body)[-1] == "run.done"
    moved = [body for body in (a2, b2) if not _skipped(rp2, body)]
    assert len(moved) == 1
    other = b2 if moved[0] is a2 else a2
    # The loser sees the winner at any step: the CAS, the moved branch or its new files.
    assert _skipped(rp2, other)[0] in ("cas_lost", "leader_moved", "leader_dirty")
    assert shas[_head(rp2)] is moved[0]


def test_a_second_run_takes_its_own_spec_after_the_first_one_was_merged(af_bin: Path, tmp_path: Path):
    """원장 #162 — 유지(초기 SPEC 무승인 baseline) — 설계 §6(개정 2027-01-02, agentflow-desk#5168): 첫 run이 커밋한 `.agent-flow/spec.md`가 leader에 합쳐진 뒤에도 두 번째 `start --spec`은 자기 요구사항을 rev 1 baseline으로 쓰고 done까지 가며, leader의 spec은 그 run의 것이 된다."""
    rp, a = _setup(af_bin, tmp_path)
    _, result = rh.to_review(rp, a, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert rp.git("show", f"HEAD:{sh.SPEC_PATH}").strip() == rh.SPEC.strip()
    b = _second(rp)
    second = rh.SPEC.replace("adds a flag", "adds a second flag")
    assert (sh.ws_of(b) / sh.SPEC_PATH).read_text() == second
    base = sh.one(rp, b["run"], "spec.baselined")
    assert base["rev"] == 1 and "adds a second flag" in str(base)
    vh.work(rp, b, {"second.txt": "y\n"})
    result = vh.cont(rp, b, extra_env=_env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert rp.git("show", f"HEAD:{sh.SPEC_PATH}").strip() == second.strip()


def test_leader_ff_never_is_the_default_and_leaves_the_leader_untouched(af_bin: Path, tmp_path: Path):
    """원장 #225 — 유지(leader ff는 사용자 선택, 기본 `never`) — 설계 §7.4·§21: team 선언이 없으면 `policy.pinned.leader_ff`는 `never`이고 `done` 뒤 leader 브랜치·작업 트리가 그대로이며 `leader_ff.skipped`도 없다."""
    rp, a = _setup(af_bin, tmp_path, team=None)
    assert sh.one(rp, a["run"], "policy.pinned")["leader_ff"] == "never"
    base = _head(rp)
    _, result = rh.to_review(rp, a, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert _head(rp) == base and not (rp.leader / "flag.txt").exists()
    assert "leader_ff" not in sh.report(result)["observed"] and _skipped(rp, a) == []


def test_leader_ff_skips_a_moved_or_dirty_leader(af_bin: Path, tmp_path: Path):
    """원장 #165·#43 — 유지(사용자 바이트를 덮지 않는다) — 설계 §32.x `feat/1b-multi` 3: run 중 사용자가 leader를 전진시키면 `leader_moved`; ff가 사용자 파일(무시된 미추적 파일 포함)을 덮게 되면 ref를 CAS로 되돌리고 `leader_dirty` — 두 경우 모두 run은 DONE이고 leader는 사용자 상태 그대로다."""
    rp, a = _setup(af_bin, tmp_path / "moved")
    _, moved = bh.fast_forward_leader(rp)
    _, result = rh.to_review(rp, a, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert _skipped(rp, a) == ["leader_moved"] and _head(rp) == moved

    rp2, a2 = _setup(af_bin, tmp_path / "dirty", extra={".gitignore": "flag.txt\n"})
    base = _head(rp2)
    (rp2.leader / "flag.txt").write_text("the user's own bytes\n")
    _, result = rh.to_review(rp2, a2, _env(tmp_path))
    assert vh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    assert _skipped(rp2, a2) == ["leader_dirty"] and _head(rp2) == base
    assert (rp2.leader / "flag.txt").read_text() == "the user's own bytes\n"
    assert rp2.git("status", "--porcelain", "--untracked-files=no").strip() == ""
