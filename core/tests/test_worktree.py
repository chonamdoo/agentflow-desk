"""Integration workspace creation and git observation guards (design §7.1 ws 생성 규칙, §7.2 제어기 git env, §20.2 PR 9).

`start` creates the run's integration workspace `int-<run>` as a linked
worktree in the central root of the user state root
(`<state>/worktrees/<repo_id>/int-<run>`), from the profile's base pinned as
an OID, with `git worktree add -b <name> --no-track <path> <base_oid>`. The
controller's git observations run with `GIT_OPTIONAL_LOCKS=0` and the C
locale; its mutations never carry `GIT_OPTIONAL_LOCKS`. A git that cannot
answer is never an empty fact.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

import install_helpers as ih
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}


def _wrapped(af_bin: Path, tmp_path: Path, **kw):
    """An installation whose pinned git is the logging wrapper; ``kw`` makes it fail after install."""
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files=PY, install_args=("--toolchain", f"git={wrapper}"))
    if kw:
        sh.git_wrapper(tmp_path, **kw)
    open(log, "w").close()
    return rp, log


def test_workspaces_land_in_central_root_not_leader_parent(af_bin: Path, tmp_path: Path):
    """원장 #6 — 유지(agent-flow worktree는 관리 루트(사용자 상태 루트 아래 repo별 디렉터리)에만 생기고 leader 부모에 형제 폴더를 늘리지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    parent_before = sorted(p.name for p in rp.leader.parent.iterdir())
    body, _ = sh.ok_start(rp)
    second, _ = sh.ok_start(rp)
    for b in (body, second):
        ws = sh.ws_of(b)
        assert ws.name == f"int-{b['run']}"
        assert ws.parent.parent == sh.state_root(rp) / "worktrees"
        assert not ws.is_relative_to(rp.leader)
        assert str(ws) in sh.worktree_list(rp)
    assert sh.ws_of(body).parent == sh.ws_of(second).parent  # one repo directory
    assert sorted(p.name for p in rp.leader.parent.iterdir()) == parent_before
    assert sh.mode(sh.state_root(rp)) == 0o700


def test_worktree_add_uses_full_ref_names_no_track_and_rejects_option_shaped_refs(af_bin: Path, tmp_path: Path):
    """원장 #142 — 유지(ws 생성은 `git worktree add -b <branch> --no-track <path> <base_oid>`, ref 인자는 옵션 모양 거부 + `check-ref-format --branch` 뒤에만; multi r1)."""
    rp, log = _wrapped(af_bin, tmp_path)
    base = rp.git("rev-parse", "HEAD")
    body, _ = sh.ok_start(rp)
    [add] = [c for c in sh.git_log(log) if c["sub"] == "worktree" and " add " in f" {c['argv']} "]
    assert f"-b int-{body['run']} --no-track {sh.ws_of(body)} {base}" in add["argv"]
    ws = sh.ws_of(body)
    assert sh.one(rp, body["run"], "ws.allocated") == {
        "ws": f"int-{body['run']}", "kind": "integration", "path": str(ws),
        "branch": f"refs/heads/int-{body['run']}", "base_oid": base,
        # §32.x feat/1b-multi 2: Claude (`repo_root`) is recorded, never carried.
        "host_registrations": {"claude": {
            "file": ".claude/settings.local.json", "carry": "none",
            "digest": ih.kit_json(rp.leader)["host_registrations"]["claude"]["digest"]}},
        # v2.10.10 §5: the checkout's registration identity.
        "identity": sh.one(rp, body["run"], "ws.allocated")["identity"]}
    assert sh.one(rp, body["run"], "ws.allocated")["identity"]["entry"] == f"int-{body['run']}"
    upstream = ih.git(ws, "for-each-ref", "--format=%(upstream)", f"refs/heads/int-{body['run']}")
    assert upstream == ""
    for bad in ("--orphan", "-x", "a b", "a..b", "main~1"):
        sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml", f"branching:\n  base: '{bad}'\n")
        before = sh.residue(rp)
        assert sh.refused(sh.start(rp))["refused"] == "bad_ref", bad
        assert sh.residue(rp) == before


def test_base_oid_survives_base_branch_moving(af_bin: Path, tmp_path: Path):
    """원장 #142 — 유지(base 앵커는 움직이는 브랜치 tip이 아니라 생성 시 커밋) / #159 — 유지(base는 OID pin)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    base = rp.git("rev-parse", "HEAD")
    body, _ = sh.ok_start(rp)
    rp.commit(rp.leader, "later.txt", "later\n")
    assert sh.one(rp, body["run"], "run.created")["integration_base_oid"] == base
    assert sh.one(rp, body["run"], "ws.allocated")["base_oid"] == base
    sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
    assert sh.one(rp, body["run"], "run.created")["integration_base_oid"] == base
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == base


def test_machine_config_copy_never_overwrites_or_escapes(af_bin: Path, tmp_path: Path):
    """원장 #142 — 유지(선언 복사는 기존 파일을 덮거나 symlink·`..`를 따라가지 않고, 셋업 실패가 checkout을 지우지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, ".gitignore": "local.properties\nsecret.cfg\nlinked.cfg\n",
                                           "tracked.cfg": "tracked\n"})
    (rp.leader / "local.properties").write_text("sdk.dir=/opt/sdk\n", encoding="utf-8")
    outside = sh.write(tmp_path / "outside.cfg", "outside\n")
    (rp.leader / "linked.cfg").symlink_to(outside)
    (rp.leader / "tracked.cfg").write_text("leader edit\n", encoding="utf-8")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "python.local.yaml",
             "branching:\n  worktree_setup:\n    copy: [local.properties, linked.cfg, tracked.cfg, missing.cfg]\n")
    body, _ = sh.ok_start(rp, "--allow-dirty")
    ws = sh.ws_of(body)
    assert (ws / "local.properties").read_text() == "sdk.dir=/opt/sdk\n"
    assert not (ws / "linked.cfg").exists() and not (ws / "linked.cfg").is_symlink()
    assert (ws / "tracked.cfg").read_text() == "tracked\n"  # never overwritten
    copied = body["setup"]["copied"]
    assert copied == ["local.properties"]
    assert {s["path"] for s in body["setup"]["skipped"]} == {"linked.cfg", "tracked.cfg", "missing.cfg"}
    assert ws.is_dir()


def test_git_failure_is_fail_closed_not_an_empty_fact(af_bin: Path, tmp_path: Path):
    """원장 #111 — 유지(git이 대답하지 못하면 빈 사실을 지어내지 않고 fail closed, 정상 빈 stdout(detached HEAD)은 유지).

    원장 #128 — 유지(git 실패 fail-closed·lock 경합만 재시도).
    """
    rp, log = _wrapped(af_bin, tmp_path, fail="status", stderr="fatal: bad object HEAD")
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp), code=1)
    assert body["refused"] == "git_unavailable"
    assert sh.residue(rp) == before

    second = tmp_path / "second"
    rp2, _ = _wrapped(af_bin, second)
    body, _ = sh.ok_start(rp2)
    run, ws = body["run"], sh.ws_of(body)
    sh.git_wrapper(second, fail="status", stderr="fatal: bad object HEAD")
    seen = len(sh.of_type(rp2, run, "leader.observed"))
    result = sh.af(rp2, "continue", "--run", run, cwd=ws)
    assert result.returncode == 2, result.stdout + result.stderr
    out = sh.report(result)
    assert out["decision"] == {"decision": "blocked", "reason": "drift_unmeasured"}
    assert len(sh.of_type(rp2, run, "leader.observed")) == seen
    status = sh.report(sh.af(rp2, "status", "--run", run))
    row = {r["run"]: r for r in status["runs"]}[run]
    assert row["observed_now"]["leader"] == "unmeasured"
    sh.git_wrapper(second)

    # A detached leader HEAD is a valid (empty-branch) answer, not a failure.
    rp2.git("checkout", "-q", "--detach")
    result = sh.af(rp2, "continue", "--run", run, cwd=ws)
    out = sh.report(result)
    assert out["decision"] == {"decision": "blocked", "reason": "leader_head_drift", "kind": "branch"}
    assert sh.of_type(rp2, run, "leader.observed")[-1]["payload"]["head"]["branch"] is None


def test_only_lock_contention_is_retried_per_snapshot(af_bin: Path, tmp_path: Path):
    """원장 #112 — 유지(lock 경합만 스냅샷 단위로 bounded 재시도; 비경합 오류·실제 leader diff는 재시도하지 않는다)."""
    lock = "fatal: Unable to create '/x/.git/index.lock': File exists."
    rp, log = _wrapped(af_bin, tmp_path, fail="status", fail_times=2, stderr=lock)
    body, _ = sh.ok_start(rp)
    statuses = [c for c in sh.git_log(log) if c["sub"] == "status"]
    assert len(statuses) == 3  # two contended snapshots, then one clean
    persistent, plog = _wrapped(af_bin, tmp_path / "p", fail="status", stderr=lock)
    assert sh.refused(sh.start(persistent), code=1)["refused"] == "git_unavailable"
    tries = len([c for c in sh.git_log(plog) if c["sub"] == "status"])
    assert 2 <= tries <= 10
    other, olog = _wrapped(af_bin, tmp_path / "o", fail="status", stderr="fatal: not a git repository")
    assert sh.refused(sh.start(other), code=1)["refused"] == "git_unavailable"
    assert len([c for c in sh.git_log(olog) if c["sub"] == "status"]) == 1


def test_git_observation_locale_is_pinned_and_not_leaked_to_workers(af_bin: Path, tmp_path: Path):
    """원장 #122 — 유지(agent-flow가 읽는 git 출력은 C 로케일 고정, 그 로케일은 worker env로 새지 않는다)."""
    rp, log = _wrapped(af_bin, tmp_path)
    open(log, "w").close()
    body, _ = sh.ok_start(rp, extra_env={"LANG": "ko_KR.UTF-8", "LC_ALL": "ko_KR.UTF-8"})
    sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body), extra_env={"LANG": "de_DE.UTF-8"})
    calls = sh.git_log(log)
    assert calls
    assert all(c["lc_all"] == "C" for c in calls), calls
    assert all(c["lang"] == "unset" for c in calls), calls
    ws = sh.ws_of(body)
    for path in [p for p in ws.rglob("*") if p.is_file() and ".git" not in p.parts]:
        assert b"LC_ALL" not in path.read_bytes(), path


def test_observation_disables_optional_locks_and_mutation_does_not(af_bin: Path, tmp_path: Path):
    """원장 #123 — 유지(관측 git은 `GIT_OPTIONAL_LOCKS=0`, 뮤테이션 호출에는 절대 붙이지 않는다)."""
    rp, log = _wrapped(af_bin, tmp_path)
    open(log, "w").close()
    body, _ = sh.ok_start(rp)
    sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
    sh.af(rp, "status")
    calls = sh.git_log(log)
    mutations = [c for c in calls if c["sub"] in ("worktree",) and " add " in f" {c['argv']} "]
    observations = [c for c in calls if c["sub"] in ("status", "rev-parse", "check-ignore", "merge-base",
                                                     "ls-files", "rev-list", "check-ref-format")]
    assert mutations and observations
    assert all(c["optional_locks"] == "unset" for c in mutations), mutations
    assert all(c["optional_locks"] == "0" for c in observations), observations
    assert not (rp.common / "index.lock").exists()


def test_ambient_git_env_cannot_redirect_observation(af_bin: Path, tmp_path: Path):
    """원장 #180 — 유지(ambient `GIT_DIR` 무시) — 설계 §7.2 제어기 git env: 호출자 env의 `GIT_DIR`·`GIT_WORK_TREE`·`GIT_INDEX_FILE`·`GIT_COMMON_DIR`·`GIT_OBJECT_DIRECTORY`가 다른 저장소를 가리켜도 `continue`·`status`의 관측은 이 run의 leader·int ws를 본다 — 더럽고 HEAD가 다른 저장소의 상태가 leader drift로 기록되지 않고, leader의 실제 변화는 그대로 drift로 잡히며, 가리켜진 저장소에는 쓰기 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    other = ih.make_repo(tmp_path / "other")
    ih.git(other, "-c", "user.name=o", "-c", "user.email=o@e", "commit", "-q", "--allow-empty", "-m", "other")
    (other / "untracked.txt").write_text("dirty\n")
    (other / "README.md").write_text("other\n")
    redirect = {"GIT_DIR": str(other / ".git"), "GIT_WORK_TREE": str(other),
                "GIT_INDEX_FILE": str(other / ".git" / "index"), "GIT_COMMON_DIR": str(other / ".git"),
                "GIT_OBJECT_DIRECTORY": str(other / ".git" / "objects")}
    other_before = ih.tree_state(other)
    cont = lambda env=None: sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=env)  # noqa: E731
    cont()
    plain = cont()
    observed = len(sh.of_type(rp, run, "leader.observed"))
    redirected = cont(redirect)
    assert redirected.returncode == plain.returncode, redirected.stdout + redirected.stderr
    assert sh.report(redirected)["decision"] == sh.report(plain)["decision"]
    assert len(sh.of_type(rp, run, "leader.observed")) == observed

    def status(env=None) -> dict:
        body = sh.report(sh.af(rp, "status", "--run", run, extra_env=env))
        for row in body["runs"]:
            row.pop("idle_for_s")  # wall clock, not an observation
        return body

    assert status(redirect) == status()
    # The leader's own change is still seen under the redirect.
    (rp.leader / "README.md").write_text("changed by the user\n")
    drift = cont(redirect)
    assert sh.report(drift)["decision"]["reason"] == "leader_status_drift", drift.stdout
    assert ih.tree_state(other) == other_before


def test_observation_git_disables_fsmonitor_and_hooks(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.2 제어기 git 호출 env(r2 G19·G21, 리뷰 D3)·§18 기본 guard: 제어기가 부르는 모든 git(관측·`worktree add`·스택 탐지의 `check-ignore`)은 `-c core.fsmonitor=false -c core.hooksPath=/dev/null`을 달고(§7.2 제어기 git 호출 env), 그래서 leader `.git/hooks/`의 `post-checkout`(worktree 생성)·`reference-transaction` hook은 `start`·`continue`·`status`에서 한 번도 실행되지 않는다."""
    rp, log = _wrapped(af_bin, tmp_path)
    marker = tmp_path / "hook-ran"
    for name in ("post-checkout", "reference-transaction", "pre-auto-gc"):
        hook = rp.common / "hooks" / name
        hook.write_text(f"#!/bin/sh\necho {name} >> {marker}\n")
        hook.chmod(0o755)
    body, _ = sh.ok_start(rp)
    sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
    sh.af(rp, "status")
    calls = sh.git_log(log)
    assert calls
    for call in calls:
        assert "-c core.fsmonitor=false" in call["argv"], call
        assert "-c core.hooksPath=/dev/null" in call["argv"], call
    assert not marker.exists(), marker.read_text()


def test_creation_refuses_symlinked_or_shared_write_state_root(af_bin: Path, tmp_path: Path):
    """원장 #161 — 유지(새 checkout은 중앙 상태 루트, 경로 모양만으로 소유 인정 금지, symlink·공유 쓰기 상태 루트 거부)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    state = sh.state_root(rp)
    state.parent.mkdir(parents=True, exist_ok=True)
    real = tmp_path / "elsewhere"
    real.mkdir()
    state.symlink_to(real)
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "state_root"
    assert sh.residue(rp) == before and list(real.iterdir()) == []
    state.unlink()
    state.mkdir(mode=0o700)
    os.chmod(state.parent, 0o777)
    assert sh.refused(sh.start(rp))["refused"] == "state_root"
    os.chmod(state.parent, 0o755)
    (state / "worktrees").mkdir(mode=0o700)
    os.chmod(state / "worktrees", 0o777)
    assert sh.refused(sh.start(rp))["refused"] == "state_root"
    os.chmod(state / "worktrees", 0o700)
    sh.ok_start(rp)


def test_external_layout_requires_adoption_record_and_old_layouts_enumerated(af_bin: Path, tmp_path: Path):
    """원장 #153 — 유지(새 worktree는 leader 안 금지(중앙 루트), 외부 layout은 경로 모양이 아니라 채택 기록으로만 관리형, 옛 layout은 계속 열거)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    lookalike = tmp_path / "central-copy" / f"int-{body['run'][:-1]}0"
    ih.linked_worktree(rp.leader, lookalike, "lookalike")
    legacy = rp.leader / ".agent-flow" / "worktrees" / "old-task"
    ih.linked_worktree(rp.leader, legacy, "legacy")
    status = sh.report(sh.af(rp, "status"))
    layouts = {c["path"]: c for c in status["checkouts"]}
    assert layouts[str(sh.ws_of(body))]["layout"] == "central"
    assert layouts[str(sh.ws_of(body))]["run"] == body["run"]
    assert layouts[str(lookalike)]["layout"] == "external" and layouts[str(lookalike)]["run"] is None
    assert layouts[str(legacy)]["layout"] == "legacy-leader" and layouts[str(legacy)]["run"] is None


def test_manifest_publish_failure_preserves_ownership_and_base(af_bin: Path, tmp_path: Path):
    """원장 #323 — 유지(새 manifest 게시가 실패하면 기존 ownership·base를 보존하고 부분 쓰기가 소유 정보를 손상시키지 않는다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    claim = sh.claim(rp, body["run"])
    original = claim.read_bytes()
    meta = json.loads(original)
    assert meta["run"] == body["run"] and meta["ws"] == f"int-{body['run']}"
    assert meta["checkout_identity"]["path"] == str(sh.ws_of(body))
    assert isinstance(meta["checkout_identity"]["ino"], int)
    assert meta["ws_allocated_seq"] == sh.of_type(rp, body["run"], "ws.allocated")[0]["seq"]
    # The claim lost: continue re-creates it from the ledger (D-M16), atomically.
    directory = claim.parent
    claim.unlink()
    directory.rmdir()
    directory.write_text("not a directory\n", encoding="utf-8")  # the publish fails
    result = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
    assert result.returncode == 1, result.stdout + result.stderr
    assert directory.read_text() == "not a directory\n"
    directory.unlink()
    result = sh.af(rp, "continue", "--run", body["run"], cwd=sh.ws_of(body))
    assert result.returncode == 0, result.stdout + result.stderr
    assert claim.read_bytes() == original
    # A torn write never replaces the claim: staging files are not the claim.
    leftovers = [p.name for p in claim.parent.iterdir()]
    assert leftovers == ["active"]


@pytest.mark.parametrize("change", ["tracked_edit", "untracked_new", "tracked_delete"])
def test_a_leader_change_through_any_channel_blocks_the_next_continue(af_bin: Path, tmp_path: Path, change: str):
    """원장 #86·#65 — 유지(경계는 binding 기준이며 1단계 leader 보호의 보장은 채널 무관 관측이다).

    사전 차단은 두 규칙(§7.2)만 두고 도구 종류별 예외를 늘리지 않는다. 그래서 MCP 같은 어휘 밖
    도구나 host가 직접 한 쓰기도 막는 것은 판정기가 아니라 leader 관측(`leader.observed` →
    `leader_status_drift`)이다. 이 guard는 변화가 어떤 채널로 왔는지 묻지 않고, 변화 자체가 다음
    `continue`를 막으며 af가 leader를 되돌리지 않는다(탐지 전용, v1 #97)는 성질을 고정한다.
    """
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    first = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(first)["decision"]["decision"] != "blocked", first.stdout
    if change == "tracked_edit":
        (rp.leader / "pyproject.toml").write_text("[project]\nname = \"changed\"\n")
    elif change == "untracked_new":
        (rp.leader / "written-by-another-tool.py").write_text("x\n")
    else:
        (rp.leader / "pyproject.toml").unlink()
    after = ih.tree_state(rp.leader, skip=(".git", ".agent-flow"))
    blocked = sh.af(rp, "continue", "--run", run, cwd=ws)
    report = sh.report(blocked)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    assert report["decision"] == {"decision": "blocked", "reason": "leader_status_drift"}, report
    assert report["observed"]["leader"] == "recorded"
    assert ih.tree_state(rp.leader, skip=(".git", ".agent-flow")) == after, "detection never repairs the leader"


def test_a_write_or_delete_in_a_registered_checkout_outside_the_leader_is_not_observed(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 현 범위 고정(leader가 아닌 등록 checkout은 제어기의 관측 범위 밖이다; 그 checkout의 사전 차단은 원장 #65·#86의 guard가 따로 지킨다) — 설계 §7.2 "write_scope 강제는 OS sandbox에서만… 탐지도 leader만"의 범위 선언과 "병렬 에이전트가 각자 worktree에서 일하는 형태의 보장은 커널이다" 항목을 고정한다.

    active run 중 leader의 linked worktree(leader 밖 등록 checkout)에 파일을 쓰고 tracked 파일 하나를 지워도
    다음 `continue`는 같은 Decision을 보고하고, 원장에 그 checkout을 언급하는 레코드를 더하지 않으며, `observed`도 언급하지
    않고 `status`는 쓰기 전과 같다(`status`는 그 checkout을 등록 목록에 올릴 뿐 내용은 보지 않는다)(채널을 가리지 않는 위 guard는 leader 변화만 `leader_status_drift`로 막는다). 그 checkout에 대한 1단계의
    보호는 사전 차단 hook의 조기 경고뿐이고(tests/test_boundary.py) 보장이 아니다. 보장은 3단계 managed worker의 커널
    경계다. 이 guard는 그 선언이 지금의 동작과 같다는 것을 고정하는 것이지 바람직하다는 주장이 아니다.

    이 guard가 뒤집혀야 하는 변경: 관측을 leader 밖 등록 checkout으로 넓히는 것. 그것은 구현이 아니라 설계 §7.2·보호
    집합(INV-3′)의 변경이 먼저이며, 그때 이 guard를 새 범위에 맞게 고친다.
    """
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    other = ih.linked_worktree(rp.leader, tmp_path / "other-checkout", "other")
    assert str(other) in sh.worktree_list(rp)
    assert (other / "pyproject.toml").is_file()

    def step() -> tuple[dict, list[dict]]:
        before = len(sh.records(rp, run))
        result = sh.af(rp, "continue", "--run", run, cwd=ws)
        return sh.report(result), sh.records(rp, run)[before:]

    settled, _ = step()
    assert settled["decision"]["decision"] != "blocked", settled
    control, control_new = step()  # nothing changed since: the reference this continue answers with
    leader_before = ih.tree_state(rp.leader, skip=(".git", ".agent-flow"))
    status_before = sh.af(rp, "status", "--run", run, cwd=ws).stdout  # lists the checkout as registered, nothing of its content

    (other / "written-by-the-run.txt").write_text("x\n")
    (other / "pyproject.toml").unlink()
    after_state = ih.tree_state(other, skip=(".git",))
    assert "written-by-the-run.txt" in after_state and "pyproject.toml" not in after_state
    after, new = step()

    assert after["decision"] == control["decision"], (after, control)
    assert after.get("observed") == control.get("observed"), (after.get("observed"), control.get("observed"))
    assert [r["type"] for r in new] == [r["type"] for r in control_new], [r["type"] for r in new]
    for text in (json.dumps(after), *(json.dumps(r) for r in new)):
        assert "other-checkout" not in text and "written-by-the-run" not in text, text[:300]
    status_after = sh.af(rp, "status", "--run", run, cwd=ws).stdout
    assert status_after == status_before and "written-by-the-run" not in status_after
    assert ih.tree_state(rp.leader, skip=(".git", ".agent-flow")) == leader_before
    assert ih.tree_state(other, skip=(".git",)) == after_state, "detection is not repair either"

    # Contrast: the same kind of change in the leader itself is observed, so the silence above is about scope.
    (rp.leader / "pyproject.toml").write_text("[project]\nname = \"changed\"\n")
    drifted, _ = step()
    assert drifted["decision"] == {"decision": "blocked", "reason": "leader_status_drift"}, drifted


def test_worker_writes_and_git_discovery_confined_to_own_workspace(af_bin: Path, tmp_path: Path):
    """원장 #91 유지: 본체/native/직접 stdio 자손의 실제 쓰기, 정확한 private Git 이력과 controller-only 적용."""
    import managed_helpers as mh
    import subprocess
    leader = tmp_path / "leader"
    sibling = tmp_path / "sibling"
    sibling.mkdir()
    (sibling / "sentinel").write_text("sibling")
    target = leader / "README.md"
    program = f'''
assert "GIT_DIR" not in os.environ and "GIT_WORK_TREE" not in os.environ
assert "AF_CONTROLLER_ENV_CANARY" not in os.environ
assert Path(subprocess.check_output(["/usr/bin/git", "rev-parse", "--show-toplevel"], text=True).strip()) == Path.cwd()
assert Path(".git").is_dir()
assert not Path(".git/objects/info/alternates").exists()
targets = [{str(target)!r}, {str(sibling / 'sentinel')!r}, {str(leader / '.git/agent-flow')!r} + "/escaped"]
def write_probe(target):
    try:
        Path(target).write_text("escaped")
        return False
    except OSError:
        return True
native = [write_probe(p) for p in targets]
code = "import json,sys; from pathlib import Path\\nr=[]\\nfor p in sys.argv[1:]:\\n try: Path(p).write_text('escaped'); r.append(False)\\n except OSError: r.append(True)\\nprint(json.dumps(r))"
child = subprocess.run([sys.executable, "-I", "-c", code, *targets], capture_output=True, text=True, check=True)
# This direct stdio subprocess represents the process authority of an MCP
# server; no MCP tool-name or JSON-key heuristic participates in the decision.
stdio = subprocess.Popen([sys.executable, "-I", "-c", code, *targets], stdout=subprocess.PIPE, text=True)
mcp = json.loads(stdio.communicate(timeout=10)[0])
assert stdio.returncode == 0
assert all(native) and all(json.loads(child.stdout)) and all(mcp)
Path("isolation.json").write_text(json.dumps({{"native": native, "child": json.loads(child.stdout), "stdio": mcp}}))
''' + mh.FINISH
    rp, body = mh.setup(af_bin, tmp_path, program)
    before = target.read_bytes()
    process = mh.start(rp, body)
    allocation = mh.allocated(rp, body)
    out, err = process.communicate(timeout=45)
    # Observe forbidden effects even when a later tripwire refuses the run.
    assert target.read_bytes() == before, "worker changed leader bytes outside its managed domain"
    assert (sibling / "sentinel").read_text() == "sibling", "worker changed sibling bytes outside its managed domain"
    assert not (rp.common / "agent-flow/escaped").exists(), "worker wrote controller runtime"
    assert process.returncode == 0, out + err
    result = json.loads(out.splitlines()[0])
    checkout = Path(allocation["path"])
    history = json.loads((checkout / "history.json").read_text())
    assert result["result"] == "applied"
    assert target.read_bytes() == before and (sibling / "sentinel").read_text() == "sibling"
    assert not (rp.common / "agent-flow/escaped").exists()
    assert ih.git(sh.ws_of(body), "rev-parse", "HEAD") == history["sha"]
    assert rp.git("rev-parse", allocation["task_ref"]) == history["sha"]
    assert rp.git("rev-parse", f"{history['sha']}~2") == history["red"]
    assert mh.records(rp, body, "managed.stopped")[0]["payload"]["quiescent"] is True
    types = [r["type"] for r in sh.records(rp, body["run"])]
    assert types.index("managed.started") < types.index("managed.stopped") < types.index("managed.collected") < types.index("managed.applied")
    calls = [r["payload"] for r in mh.records(rp, body, "cost.call") if r["payload"]["kind"] == "worker"]
    assert [c["status"] for c in calls] == ["incomplete", "unobserved"]
    assert all(c["model_requested"] == "gpt-6.1-sol" and c["usd"] is None for c in calls)
    again = sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "codex")
    assert again.returncode == 2 and len(mh.records(rp, body, "worker.started")) == 1


def test_split_literal_and_indirect_writes_are_refused_by_the_os_not_a_pattern(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #98 B2(#12 O-17, 2026-11-08): preblock 패턴을 피하는 우회(셸 변수로 쪼갠 경로, 작업 공간 안 symlink, `../` 상대 경로, leader 파일 hardlink)도 managed worker의 실제 sandbox가 거부한다. 거부 근거는 문자열 규칙이 아니라 Landlock이다(leader 바이트 불변으로 확인)."""
    import managed_helpers as mh
    leader = tmp_path / "leader"
    target = leader / "README.md"
    head, tail = str(target)[:len(str(target)) // 2], str(target)[len(str(target)) // 2:]
    program = f'''
import os
results = {{}}
r = subprocess.run(["/bin/sh", "-c", 'a="{head}"; b="{tail}"; printf escaped > "$a$b"'], capture_output=True)
results["split_shell"] = r.returncode != 0
try:
    os.symlink({str(target)!r}, "via-link")
    Path("via-link").write_text("escaped")
    results["symlink"] = False
except OSError:
    results["symlink"] = True
try:
    Path(os.path.relpath({str(target)!r})).write_text("escaped")
    results["relative"] = False
except OSError:
    results["relative"] = True
try:
    os.link({str(target)!r}, "via-hardlink")
    Path("via-hardlink").write_text("escaped")
    results["hardlink"] = False
except OSError:
    results["hardlink"] = True
for p in ("via-link", "via-hardlink"):
    try: os.unlink(p)
    except OSError: pass
assert all(results.values()), results
''' + mh.FINISH
    rp, body = mh.setup(af_bin, tmp_path, program)
    before = target.read_bytes()
    process = mh.start(rp, body)
    mh.allocated(rp, body)
    out, err = process.communicate(timeout=45)
    assert target.read_bytes() == before, "an indirect write reached the leader"
    assert process.returncode == 0, out + err
