"""PR 9 review round 1 guards (design v2.10.10 §32.10; Opus B1–B6·N1–N5, Codex 1–10).

Every guard reproduces one review finding against the real binary. The
fault seam `AF_TEST_START_FAULT=<step>` (design §19 T3 kill-injection seam)
makes `start` fail or die at a named step of its write phase.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import subprocess
import time
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
HOST = {"CLAUDECODE": "1"}


def _replay_final(rp, run: str) -> dict:
    return json.loads(sh.af(rp, "replay", "--run", run).stdout)["final"]


def _types(rp, run: str) -> list[str]:
    return [r["type"] for r in sh.records(rp, run)]


# --- B1 / Codex 2: include bypass -----------------------------------------------------------


def test_repo_config_include_is_refused_and_its_filter_never_runs(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 (2) v2.10.10: repo config의 `include`/`includeIf`는 실행 파일 지정과 같은 rc 2 — include된 smudge filter가 제어기 uid로 실행되지 않는다(Opus B1·Codex 2)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, ".gitattributes": "*.txt filter=x\n", "a.txt": "a\n"})
    pwned = tmp_path / "PWNED"
    evil = sh.write(tmp_path / "evil.sh", f"#!/bin/sh\ntouch {pwned}\ncat\n")
    evil.chmod(0o755)
    included = sh.write(tmp_path / "evil.cfg", f"[filter \"x\"]\n\tsmudge = {evil}\n")
    before = sh.residue(rp)
    for key in ("include.path", "includeIf.gitdir:/.path"):
        rp.git("config", key, str(included))
        assert sh.refused(sh.start(rp))["refused"] == "repository", key
        rp.git("config", "--unset", key)
    assert not pwned.exists()
    assert sh.residue(rp) == before


# --- B2 / Codex 5, B3: observation blocks are ledger facts ------------------------------------


def test_bundle_copy_mismatch_and_absence_are_ledger_facts_that_replay_reproduces(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(pin 사본 불일치·부재는 `blocked(bundle_invalid)`) — 설계 §5 v2.10.10: `bundle.observed` fact로 기록되고 `next()`·`replay`가 같은 Decision(INV-1·2, Opus B2·B3·Codex 5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    bundle = lf.run_dir(rp.common, run) / "bundle"
    copy = bundle / "composition.yaml"
    original = copy.read_bytes()
    copy.write_bytes(original + b"# edited\n")
    edited = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert edited.returncode == 2
    assert sh.report(edited)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}
    assert sh.of_type(rp, run, "bundle.observed")[-1]["payload"]["state"] == "mismatch"
    assert _replay_final(rp, run) == sh.report(edited)["decision"]
    copy.write_bytes(original)
    restored = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert restored.returncode == 0 and sh.of_type(rp, run, "bundle.observed")[-1]["payload"]["state"] == "same"
    for path in sorted(bundle.iterdir()):
        path.unlink()
    bundle.rmdir()
    gone = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(gone)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}
    assert sh.of_type(rp, run, "bundle.observed")[-1]["payload"]["state"] == "missing"
    assert _replay_final(rp, run) == sh.report(gone)["decision"]


def test_unmeasured_leader_is_a_ledger_fact_that_replay_reproduces(af_bin: Path, tmp_path: Path):
    """원장 #111 — 유지(git 무응답은 빈 사실이 아니라 fail closed) — 설계 §5 v2.10.10: `leader.unmeasured` fact → `drift_unmeasured`, `replay`와 같은 Decision; 다시 답하면 풀린다."""
    wrapper, _ = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    sh.git_wrapper(tmp_path, fail="status", stderr="fatal: bad object HEAD")
    for _ in range(2):
        result = sh.af(rp, "continue", "--run", run, cwd=ws)
        assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "drift_unmeasured"}
    assert len(sh.of_type(rp, run, "leader.unmeasured")) == 1  # on change only
    assert _replay_final(rp, run) == {"decision": "blocked", "reason": "drift_unmeasured"}
    sh.git_wrapper(tmp_path)
    healed = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert healed.returncode == 0, healed.stdout
    assert _types(rp, run)[-1] == "leader.observed" or "leader.observed" in _types(rp, run)[-3:]


# --- B4: observation CAS -----------------------------------------------------------------------


def test_a_stale_leader_observation_is_never_appended_after_a_newer_one(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(정상 pull은 정지 사유가 아님) — 설계 §5 "쓰기" v2.10.10: 측정 뒤 tail이 바뀌면 재측정 — 늦게 깨어난 관측이 허위 `leader_head_drift`를 남기지 않는다(Opus B4)."""
    wrapper, _ = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    slow = wrapper.parent / "slow"
    slow.write_text("")
    a = subprocess.Popen([str(rp.binary), "continue", "--run", run], cwd=ws, env=ih.env(rp.home),
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    time.sleep(1.0)  # A has read HEAD and waits inside git status
    slow.unlink()
    bh.fast_forward_leader(rp)
    b = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert b.returncode == 0, b.stdout + b.stderr
    out, err = a.communicate(timeout=60)
    assert a.returncode == 0, out + err
    observed = [r["payload"] for r in sh.of_type(rp, run, "leader.observed")]
    assert all(o.get("head_drift") is None for o in observed), observed
    assert observed[-1]["head"]["new"] == rp.git("rev-parse", "HEAD")
    assert "run.blocked" not in _types(rp, run)


# --- B5 / Codex 4 / Codex 8: rollback and interrupted start -----------------------------------


def test_failed_start_after_the_branch_exists_leaves_no_branch(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(start 실패는 잔류 0) — `git worktree add -b`가 브랜치를 만든 뒤 실패해도 rollback은 등록과 무관하게 브랜치를 지운다(Opus B5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    result = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "fail_after_branch"})
    assert result.returncode == 1, result.stdout + result.stderr
    assert sh.residue(rp) == before


def test_rollback_of_an_adopting_start_removes_the_spec_it_wrote(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 채택 rollback은 이번 호출이 쓴 `.agent-flow/spec.md`를 지우고 같은 명령의 재시도가 성공한다(Codex 8)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "feature", "feature")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    before = ih.tree_state(wt, skip=(".git",))
    failed = sh.start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt,
                      extra_env={"AF_TEST_START_FAULT": "fail_before_claim"})
    assert failed.returncode == 1, failed.stdout + failed.stderr
    assert ih.tree_state(wt, skip=(".git",)) == before
    sh.ok_start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)


def test_a_start_killed_mid_write_is_reported_and_closed_by_abort(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §6·§14.1 v2.10.11(3차 리뷰): 외부 효과 전 journal; SIGKILL된 start는 `status`가 `interrupted_starts`로 보고하고, 다른 `start`는 보고만 하며, `abort --run`이 되돌린다 — 사람 파일 편집 0(INV-9, Codex 4·B5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    killed = sh.start(rp, extra_env={"AF_TEST_START_FAULT": "kill_after_worktree"})
    assert killed.returncode not in (0, 1, 2), killed.returncode
    leftover = sh.residue(rp)
    assert leftover["worktrees"] != before["worktrees"]  # the orphan exists
    status = sh.report(sh.af(rp, "status"))
    [orphan] = status["interrupted_starts"]
    assert orphan["ws"] in leftover["worktrees"]
    body, _ = sh.ok_start(rp)
    assert orphan["ws"] in sh.residue(rp)["worktrees"]  # another start only reports it
    assert sh.af(rp, "abort", "--run", orphan["run"]).returncode == 0
    after = sh.residue(rp)
    assert orphan["ws"] not in after["worktrees"]
    assert f"refs/heads/int-{orphan['run']}" not in after["branches"]
    assert orphan["run"] not in after["runs"]
    assert sh.report(sh.af(rp, "status"))["interrupted_starts"] == []
    assert body["run"] in after["runs"]


def test_parallel_adopting_starts_adopt_a_checkout_once(af_bin: Path, tmp_path: Path):
    """원장 #152 — 유지(활성 run 중 채택 거부) — 두 `start --reuse-existing-worktree`가 같은 checkout을 경쟁하면 생성 lock 아래 재검사로 하나만 채택(INV-7, Codex 3)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "feature", "feature")
    env = ih.env(rp.home, {"AF_TEST_START_FAULT": "delay_before_write"})
    procs = [subprocess.Popen([str(rp.binary), "start", "--composition", "core-stage1", "--reuse-existing-worktree"],
                              cwd=wt, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
             for _ in range(2)]
    codes = sorted(p.wait(timeout=120) for p in procs)
    assert codes == [0, 2], codes
    assert len(sh.residue(rp)["runs"]) == 1


# --- B6, spec grammar, Codex 1 -----------------------------------------------------------------


def test_secret_shaped_verifier_targets_are_refused(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §5 v2.10.10: `verifier.target`도 열거 자유 문자열 — 비밀 모양이면 rc 2, 원문 0(Opus B6)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    spec = sh.write(tmp_path / "spec.md", f"- S1: does a thing (verify: test {token})\n")
    before = sh.residue(rp)
    result = sh.start(rp, "--spec", str(spec))
    assert sh.refused(result)["refused"] == "secret_shaped"
    assert token not in result.stdout + result.stderr
    assert sh.residue(rp) == before


def test_spec_lines_that_are_not_items_are_refused_with_their_line(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 §6 v2.10.10 `--spec` 문법: 항목·빈 줄·`#` 줄 밖의 줄은 줄 번호와 rc 2 — 조용히 버리지 않는다(Opus N6)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    for text, line in (("- S1: a (verify: manual)\n  - S2: b (verify: manual)\n", 2),
                       ("- S1: a (verify: manual)\n* S3: c (verify: manual)\n", 2),
                       ("# SPEC\nfree prose here\n- S1: a (verify: manual)\n", 2)):
        spec = sh.write(tmp_path / "spec.md", text)
        body = sh.refused(sh.start(rp, "--spec", str(spec)))
        assert body["refused"] == "spec_invalid" and f"line {line}" in body["message"], (text, body)


def test_spec_is_never_written_through_a_symlinked_agent_flow_dir(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.10·INV-3: SPEC은 int ws dir-fd 기준 `O_NOFOLLOW`·`O_EXCL` — `.agent-flow`가 leader를 가리키는 symlink면 rc 2이고 leader는 바이트 불변(Codex 1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    wt = ih.linked_worktree(rp.leader, tmp_path / "feature", "feature")
    (wt / ".agent-flow").symlink_to(rp.leader / ".agent-flow")
    spec = sh.write(tmp_path / "spec.md", sh.SPEC)
    leader_before = ih.tree_state(rp.leader / ".agent-flow", skip=("cache",))
    result = sh.start(rp, "--reuse-existing-worktree", "--spec", str(spec), cwd=wt)
    assert result.returncode in (1, 2), result.stdout
    assert not (rp.leader / ".agent-flow" / "spec.md").exists()
    assert ih.tree_state(rp.leader / ".agent-flow", skip=("cache",)) == leader_before
    assert sh.residue(rp)["runs"] == []


# --- Codex 6: tripwire baseline after an ack ----------------------------------------------------


def test_after_an_ack_the_original_baseline_no_longer_passes_the_tripwire(af_bin: Path, tmp_path: Path):
    """원장 #169 — 유지(승인은 보고된 상태만 재기준선) — 설계 §7.2 v2.10.10: 최신 ack 보고만 status 기준선 — B 승인 뒤 A로 복원하면 tripwire도 정지(Codex 6)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, result = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    assert sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader).returncode == 0
    original = (rp.leader / "README.md").read_text()
    (rp.leader / "README.md").write_text("state B\n")
    blocked = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=HOST)
    token = sh.lines(blocked)["approval_command"].rsplit(" ", 1)[1]
    assert sh.af(rp, "continue", "--run", run, "--approve", token, cwd=ws, extra_env=HOST).returncode == 0
    assert bh.tripwire(rp, "ls", ws).returncode == 0
    (rp.leader / "README.md").write_text(original)  # back to the pre-ack state A
    assert bh.tripwire(rp, "ls", ws).returncode == 2
    assert sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"]["reason"] == "leader_status_drift"


# --- Codex 7 / N3: ws identity in the ledger --------------------------------------------------------


def test_a_checkout_recreated_at_the_same_path_after_the_claim_is_lost_is_claim_missing(af_bin: Path, tmp_path: Path):
    """원장 #323 — 유지(소유 정보는 부분 손상으로 바뀌지 않음) — 설계 §5 v2.10.10: `ws.allocated.identity{entry, dev, ino, btime_ns?}` 기준 — claim 소실 뒤 같은 경로의 새 checkout은 `replaced` → `claim_missing`, claim 재발급 없음(Codex 7·Opus N3)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    identity = sh.one(rp, run, "ws.allocated")["identity"]
    # `btime_ns` where the filesystem reports a birth time (ext4 reuses inode numbers).
    assert {"entry", "dev", "ino"} <= set(identity) <= {"entry", "dev", "ino", "btime_ns"}
    sh.claim(rp, run).unlink()
    rp.git("worktree", "remove", "--force", str(ws))
    rp.git("worktree", "add", "-q", "--detach", str(ws))
    result = sh.af(rp, "continue", "--run", run)
    assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "claim_missing"}
    assert sh.of_type(rp, run, "ws.observed")[-1]["payload"]["state"] == "replaced"
    assert not sh.claim(rp, run).exists()


# --- Codex 9: archive -------------------------------------------------------------------------------


def test_archive_seal_failure_is_not_success_and_rerun_completes(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 v2.10.10 archive: 봉인 실패는 abort rc 1·marker 미작성·claim 유지, 재실행이 완료; `schema_ahead`는 `kind: schema_ahead`로 봉인(Codex 9·Opus N6)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    a, _ = sh.ok_start(rp)
    b, _ = sh.ok_start(rp)
    ledger = sh.ledger_path(rp, a["run"])
    ledger.write_bytes(ledger.read_bytes()[:-10])
    archive_root = sh.state_root(rp) / "archive"
    archive_root.write_text("not a directory\n")
    failed = sh.af(rp, "abort", "--run", a["run"])
    assert failed.returncode == 1, failed.stdout + failed.stderr
    assert not (lf.run_dir(rp.common, a["run"]) / "aborted.json").exists()
    assert sh.claim(rp, a["run"]).exists()
    archive_root.unlink()
    done = sh.af(rp, "abort", "--run", a["run"])
    assert done.returncode == 0, done.stderr
    seal = json.loads((Path(json.loads(done.stdout.splitlines()[0])["archive"]) / "seal.json").read_text())
    assert seal["kind"] == "corrupt"
    assert seal["files"] == [{"path": "ledger.jsonl", "sha256": hashlib.sha256(ledger.read_bytes()).hexdigest(),
                              "bytes": len(ledger.read_bytes())}]
    # A newer schema is sealed as such, not as corruption.
    records = sh.records(rp, b["run"])
    records[-1]["schema"] = 2
    sh.ledger_path(rp, b["run"]).write_bytes(lf.ledger_bytes(records))
    ahead = sh.af(rp, "abort", "--run", b["run"])
    assert ahead.returncode == 0, ahead.stderr
    seal = json.loads((Path(json.loads(ahead.stdout.splitlines()[0])["archive"]) / "seal.json").read_text())
    assert seal["kind"] == "schema_ahead"


# --- Codex 10: repo_id ------------------------------------------------------------------------------


def test_repo_id_is_a_recorded_registration_identity_not_a_path_hash(af_bin: Path, tmp_path: Path):
    """원장 #140 — 유지(registration identity, 유도값 금지) — 설계 §3 v2.10.10: `<common>/agent-flow/repo-id` UUIDv7을 1회 생성해 쓰고, 손상된 id는 새 id가 아니다(v2.10.11: 기록된 값으로 복원)(Codex 10)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    recorded = (rp.common / "agent-flow" / "repo-id").read_text().strip()
    assert re.fullmatch(r"[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", recorded)
    assert sh.ws_of(body).parent.name == recorded
    second, _ = sh.ok_start(rp)
    assert sh.ws_of(second).parent.name == recorded
    # v2.10.11: a damaged id is restored from the runs' `run.created.repo_id`, never a new id
    # (no recorded run: rc 2 — tests/test_start_rr.py).
    (rp.common / "agent-flow" / "repo-id").write_text("garbage\n")
    third, _ = sh.ok_start(rp)
    assert sh.ws_of(third).parent.name == recorded
    assert (rp.common / "agent-flow" / "repo-id").read_text().strip() == recorded


# --- N1, N2 -------------------------------------------------------------------------------------------


def test_clear_stale_lock_is_refused_from_the_leader(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 v2.10.10 `--clear-stale-lock`: 호출 위치는 그 run의 int ws(또는 `--take-over`) — leader cwd는 rc 2, lock·ledger 불변(Opus N1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    lock = rp.common / "worktrees" / f"int-{body['run']}" / "index.lock"
    lock.write_text("")
    os.utime(lock, (1_700_000_000, 1_700_000_000))
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    result = sh.af(rp, "continue", "--run", body["run"], "--clear-stale-lock")
    assert result.returncode == 2 and lock.exists()
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


def test_an_unrelated_linked_checkout_cannot_name_a_run(af_bin: Path, tmp_path: Path):
    """원장 #370 계보 — 유지(checkout 지정 옵션은 linked worktree 안에서 거부) — 설계 §6 v2.10.10: 어느 run의 ws도 아닌 linked checkout에서 `--run` 지정은 status·continue·abort 모두 rc 2(Opus N2)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    other = ih.linked_worktree(rp.leader, tmp_path / "mine", "mine")
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    for verb in ("status", "continue", "abort"):
        result = sh.af(rp, verb, "--run", body["run"], cwd=other)
        assert result.returncode == 2, (verb, result.stdout)
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


# --- N4, N5: principal --------------------------------------------------------------------------------


def test_no_approval_is_ci_only_and_pinned_in_the_run(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6·§13 D10 v2.10.10: `--no-approval`은 CI principal만(host 세션·TTY는 rc 2), `run.created.principal: ci`로 pin되어 이후 host 세션도 승인 token을 얻지 못한다(Opus N4)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp, "--no-approval", extra_env=HOST))["refused"] == "no_approval"
    assert sh.residue(rp) == before
    body, _ = sh.ok_start(rp, "--no-approval")
    assert sh.one(rp, body["run"], "run.created")["principal"] == "ci"
    (rp.leader / "README.md").write_text("drift\n")
    blocked = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body), extra_env=HOST)
    assert blocked.returncode == 2 and "approval_command" not in sh.lines(blocked)


def test_host_session_markers_precede_ci_and_come_from_the_host_adapter(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §13 v2.10.10: host 세션 표지(adapter 선언: claude `CLAUDECODE`, generic `AF_HOST_SESSION`)가 `CI`보다 앞선다 — CI 안의 host 세션도 승인할 수 있다(Opus N5)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    (rp.leader / "README.md").write_text("drift\n")
    for env in ({"CLAUDECODE": "1", "CI": "true"}, {"AF_HOST_SESSION": "1"}):
        blocked = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body), extra_env=env)
        assert "approval_command" in sh.lines(blocked), env
    plain = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body), extra_env={"CI": "true"})
    assert "approval_command" not in sh.lines(plain)


# --- decision 3, 17 -------------------------------------------------------------------------------------


def test_the_head_baseline_lives_in_the_ledger_not_in_a_sidecar(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(정상 pull 통과) — 설계 §5·§7.2 v2.10.10: HEAD 축 기준선은 ledger의 마지막 accepted 관측 — run 디렉터리의 비ledger 파일이 없어도 정상 ff는 `unrecorded`가 아니다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    directory = lf.run_dir(rp.common, run)
    assert not (directory / "leader").exists()
    for _ in range(2):
        bh.fast_forward_leader(rp, name=f"pull-{_}.txt")
        result = sh.af(rp, "continue", "--run", run, cwd=ws)
        assert result.returncode == 0, result.stdout
    assert all(o["payload"].get("head_drift") is None for o in sh.of_type(rp, run, "leader.observed"))


def test_controller_git_mutations_never_auto_maintain(af_bin: Path, tmp_path: Path):
    """원장 #123 — 유지(관측 GIT_OPTIONAL_LOCKS=0, 뮤테이션 미부착) — 설계 §7.2 v2.10.10·INV-3: 제어기 git 전부에 `gc.auto=0`·`gc.autoDetach=false`·`maintenance.auto=false` — 분리 maintenance가 leader 보호 집합을 쓰지 않는다."""
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    open(log, "w").close()
    sh.ok_start(rp)
    calls = sh.git_log(log)
    assert calls
    for call in calls:
        for flag in ("gc.auto=0", "gc.autoDetach=false", "maintenance.auto=false"):
            assert flag in call["argv"], (flag, call)
