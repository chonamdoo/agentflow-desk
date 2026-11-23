"""#149 PR-1 guards: `evidence.integrity` names `verification_target_changed{paths}` (design §9)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh
from fix149_helpers import FixtureBroken, fixture_step

FLAG = "verification_target_changed"
PROFILE = ".agent-flow/profiles/fixture.yaml"
LOCAL = ".agent-flow/stacks.local.yaml"
WEAKER = vh.profile_yaml([])


def _start(af_bin: Path, tmp_path: Path, *, tracked: dict[str, str] | None = None):
    """An installed leader whose base commit holds `tracked`, a started run at its work node, reviewers that approve."""
    with fixture_step("install and base commit"):
        paths = rh.write_fixture(tmp_path)
        files = {"gate.py": rh.PASS_GATE, **(tracked or {})}
        rp = sh.setup(af_bin, tmp_path, files=files, install_args=rh.install_args(paths))
        sh.write(rp.leader / PROFILE, rh.profile_yaml())
        spec = sh.write(tmp_path / "spec.md", rh.SPEC)
    with fixture_step("start"):
        body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec))
    with fixture_step("spec and plan to the work node"):
        sh.to_work(rp, body["run"], None, ws=sh.ws_of(body))
    return rp, body, rh.config(tmp_path, {})


def _commit(rp, body: dict, files: dict[str, str | None], message: str = "work") -> str:
    """The worker's commit: `files` written, `None` deleted. Returns the new HEAD; the handoff is attested."""
    root = vh.ws(body)
    with fixture_step("the worker's commit"):
        writes = {k: v for k, v in files.items() if v is not None}
        if writes:
            for rel, text in writes.items():
                path = root / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
        for rel, text in files.items():
            if text is None:
                os.remove(root / rel)
        rp.git("add", "-A", "-f", "--", *files.keys(), cwd=root)
        rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", message, cwd=root)
        vh.attest_handoff(rp, body)
        return rp.git("rev-parse", "HEAD", cwd=root)


def _integrity(rp, body: dict, sha: str) -> list[dict]:
    return [r["payload"] for r in vh.of_type(rp, body, "evidence.integrity") if r["payload"]["sha"] == sha]


def _scenario(af_bin: Path, tmp_path: Path, worker: dict[str, str | None], *, tracked: dict[str, str] | None = None) -> dict:
    """Start a run (base holds `tracked`), the worker commits `flag.txt` + `worker`, `continue` verifies and reviews."""
    rp, body, env = _start(af_bin, tmp_path, tracked=tracked)
    head = _commit(rp, body, {"flag.txt": "x\n", **worker})
    result = vh.cont(rp, body, extra_env=env)
    with fixture_step("read post-continue ledger"):
        verify = [r["payload"] for r in vh.results(rp, body) if r["payload"]["sha"] == head]
        integrity = _integrity(rp, body, head)
        records = vh.records(rp, body)
        decision = vh.decision(result)
    if not (verify and verify[-1]["result"] == "green"):
        raise FixtureBroken(f"verify is not green: {verify} {result.stdout[-400:]} {result.stderr[-400:]}")
    if len(integrity) != 1:
        raise FixtureBroken(f"expected exactly one integrity record for the sha: {integrity}")
    return {"rp": rp, "body": body, "env": env, "head": head, "result": result, "integrity": integrity[0],
            "types": [r["type"] for r in records], "decision": decision}


def _assert_flagged(facts: dict, path: str) -> None:
    flags = facts["integrity"]["flags"]
    assert facts["integrity"]["ok"] is False and flags.get(FLAG) == {"paths": [path]}, facts["integrity"]
    assert "run.done" not in facts["types"], facts["types"][-6:]
    assert facts["decision"] == {"decision": "blocked", "reason": "done_unmet", "missing": ["integrity"]}, facts["decision"]


def _assert_clean(facts: dict) -> None:
    assert facts["integrity"]["ok"] is True and facts["integrity"]["flags"] == {}, facts["integrity"]
    assert facts["decision"] == {"decision": "done"} and facts["types"][-1] == "run.done", (facts["decision"], facts["types"][-4:])


@pytest.mark.parametrize("module,name", [(sh, "setup"), (sh, "ok_start"), (sh, "to_work"), (vh, "attest_handoff")])
def test_c_a_broken_preparation_step_is_a_fixture_error_not_a_failed_expectation(
        af_bin: Path, tmp_path: Path, monkeypatch, module, name: str):
    """원장 해당 없음 — #149 P1 검토 S4: 공유 준비 helper 안의 assert가 실패해도 `AssertionError`가 아니라 `FixtureBroken`이 된다."""
    def broken(*args, **kwargs):
        assert False, f"{name} broke"
    monkeypatch.setattr(module, name, broken)
    with pytest.raises(FixtureBroken, match=f"{name} broke"):
        _scenario(af_bin, tmp_path, {})


def test_r3a_a_tracked_profile_that_is_modified_is_flagged_and_not_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 R3a: base에 추적된 `.agent-flow/profiles/fixture.yaml`을 worker 커밋이 수정(gate 제거)하면 이 run은 pin된 사본으로 verify green이어도 integrity가 그 경로를 `verification_target_changed`로 표시하고 `run.done`은 기록되지 않는다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    _assert_flagged(facts, PROFILE)


def test_r3b_an_added_stacks_local_yaml_is_flagged_and_not_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 R3b: worker 커밋이 `.agent-flow/stacks.local.yaml`을 새로 추가(A)해도 같은 flag가 그 경로를 이름 붙인다."""
    facts = _scenario(af_bin, tmp_path, {LOCAL: "stacks: []\n"})
    _assert_flagged(facts, LOCAL)


def test_r3c_a_deleted_profile_is_flagged_and_not_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 R3c: base에 추적된 profile을 worker 커밋이 삭제(D)해도 같은 flag가 그 경로를 이름 붙이고 `run.done`은 없다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: None}, tracked={PROFILE: rh.profile_yaml()})
    _assert_flagged(facts, PROFILE)


def test_r3d_the_match_is_casefolded(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1(FIX §3.0 casefold): 대소문자만 다른 경로 `.Agent-Flow/PROFILES/Other.yaml`도 대상이며 결과 경로는 원래 바이트다."""
    path = ".Agent-Flow/PROFILES/Other.yaml"
    facts = _scenario(af_bin, tmp_path, {path: WEAKER})
    _assert_flagged(facts, path)


@pytest.mark.parametrize(
    "path",
    [
        ".agent-\ufb02ow/profiles/a.yaml",
        ".agent-flow/pro\ufb01les/a.yaml",
        ".agent-flow/\ufb06acks.local.yaml",
        ".agent-flow/stac\u212as.local.yaml",
    ],
)
def test_r3e_unicode_full_casefold_ligatures_and_kelvin_are_flagged(af_bin: Path, tmp_path: Path, path: str):
    """원장 해당 없음 — #149 P1 B2: Unicode full case folding 합자(`ﬀ`..`ﬆ`)와 Kelvin(`K`) 경로도 `verification_target_changed` 대상이며 원래 바이트를 유지한다."""
    facts = _scenario(af_bin, tmp_path, {path: WEAKER})
    _assert_flagged(facts, path)


def test_b1_submodule_gitlink_with_gitmodules_ignore_all_is_flagged_and_not_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P1 B1: `.gitmodules`가 `ignore = all`인 submodule gitlink(`.agent-flow/profiles/sub`)의 포인터 변경도 `--ignore-submodules=none`으로 탐지되어 `verification_target_changed`가 나고 `run.done`이 되지 않는다."""
    sub_path = ".agent-flow/profiles/sub"
    with fixture_step("init submodule repo and base gitlink"):
        sub = tmp_path / "subrepo"
        sub.mkdir()
        subprocess.run(["git", "init", "-q", "-b", "main"], cwd=sub, check=True)
        (sub / "p.yaml").write_text("id: sub\n", encoding="utf-8")
        subprocess.run(["git", "add", "p.yaml"], cwd=sub, check=True)
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "s1"], cwd=sub, check=True)
        s1 = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=sub, text=True).strip()
        (sub / "p.yaml").write_text("id: sub2\n", encoding="utf-8")
        subprocess.run(["git", "add", "p.yaml"], cwd=sub, check=True)
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "s2"], cwd=sub, check=True)
        s2 = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=sub, text=True).strip()

        paths = rh.write_fixture(tmp_path)
        gitmodules = f'[submodule "prof"]\n\tpath = {sub_path}\n\turl = {sub}\n\tignore = all\n'
        rp = sh.setup(af_bin, tmp_path, files={"gate.py": rh.PASS_GATE, ".gitmodules": gitmodules},
                      install_args=rh.install_args(paths))
        rp.git("update-index", "--add", "--cacheinfo", f"160000,{s1},{sub_path}")
        rp.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "pin submodule")
        (rp.leader / sub_path).mkdir(parents=True, exist_ok=True)
        sh.write(rp.leader / PROFILE, rh.profile_yaml())
        spec = sh.write(tmp_path / "spec.md", rh.SPEC)
        body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec))
        sh.to_work(rp, body["run"], None, ws=sh.ws_of(body))
        env = rh.config(tmp_path, {})

    with fixture_step("worker updates submodule gitlink pointer"):
        ws = vh.ws(body)
        (ws / "flag.txt").write_text("x\n", encoding="utf-8")
        rp.git("add", "flag.txt", cwd=ws)
        rp.git("update-index", "--cacheinfo", f"160000,{s2},{sub_path}", cwd=ws)
        rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "bump submodule", cwd=ws)
        vh.attest_handoff(rp, body)
        head = rp.git("rev-parse", "HEAD", cwd=ws)

    result = vh.cont(rp, body, extra_env=env)
    with fixture_step("read post-continue ledger"):
        verify = [r["payload"] for r in vh.results(rp, body) if r["payload"]["sha"] == head]
        integrity = _integrity(rp, body, head)
        records = vh.records(rp, body)
        decision = vh.decision(result)
    if not (verify and verify[-1]["result"] == "green"):
        raise FixtureBroken(f"verify is not green: {verify} {result.stdout[-400:]} {result.stderr[-400:]}")
    if len(integrity) != 1:
        raise FixtureBroken(f"expected exactly one integrity record: {integrity}")
    facts = {"integrity": integrity[0], "types": [r["type"] for r in records], "decision": decision}
    _assert_flagged(facts, sub_path)


def test_c_notes_a_change_under_agent_flow_that_is_not_a_profile_is_no_flag(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 대조군(S1): `.agent-flow/notes.md` 변경은 flag가 아니다."""
    facts = _scenario(af_bin, tmp_path, {".agent-flow/notes.md": "notes\n"})
    _assert_clean(facts)


def test_c_prefix_a_sibling_directory_named_profiles_x_is_no_flag(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 대조군: `.agent-flow/profiles-x/a.yaml`은 `.agent-flow/profiles/` 아래가 아니다."""
    facts = _scenario(af_bin, tmp_path, {".agent-flow/profiles-x/a.yaml": WEAKER})
    _assert_clean(facts)


def test_c_plain_a_legitimate_change_reaches_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 대조군: profile을 건드리지 않은 변경은 verify green, integrity ok(`flags: {}`), 두 reviewer 승인으로 `run.done`에 닿는다."""
    facts = _scenario(af_bin, tmp_path, {})
    _assert_clean(facts)


def test_r3_exit_reverting_the_profile_commit_makes_the_verdict_stale_and_the_run_reaches_done(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 R3-exit: flag가 난 run의 출구는 대상 경로를 base 상태로 복원하는 새 커밋이다 — 새 HEAD가 이전 판정을 stale로 만들고 다음 `continue`가 다시 verify해 `run.done`에 닿는다(INV-9 resume-closed)."""
    rp, body, env = _start(af_bin, tmp_path, tracked={PROFILE: rh.profile_yaml()})
    first = _commit(rp, body, {"flag.txt": "x\n"})
    edit = _commit(rp, body, {PROFILE: WEAKER}, "weaken the profile")
    vh.cont(rp, body, extra_env=env)
    flagged = _integrity(rp, body, edit)
    if len(flagged) != 1 or not any(r["payload"]["sha"] == edit for r in vh.results(rp, body)):
        raise FixtureBroken(f"the edited sha was not verified once: {flagged}")
    assert flagged[0]["flags"].get(FLAG) == {"paths": [PROFILE]}, flagged[0]
    assert "run.done" not in [r["type"] for r in vh.records(rp, body)]
    ws = vh.ws(body)
    with fixture_step("the revert commit"):
        rp.git("-c", "user.name=w", "-c", "user.email=w@e", "revert", "--no-edit", "HEAD", cwd=ws)
        vh.attest_handoff(rp, body)
        reverted = rp.git("rev-parse", "HEAD", cwd=ws)
    if reverted in (edit, first):
        raise FixtureBroken("the revert did not make a new commit")
    result = vh.cont(rp, body, extra_env=env)
    types = [r["type"] for r in vh.records(rp, body)]
    again = _integrity(rp, body, reverted)
    assert len(again) == 1 and again[0]["ok"] is True and again[0]["flags"] == {}, again
    assert any(r["payload"]["sha"] == reverted for r in vh.results(rp, body)), "no second verify"
    assert vh.decision(result) == {"decision": "done"} and types[-1] == "run.done", (vh.decision(result), types[-6:])


def _exit_notice(text: str, run: str) -> None:
    assert "restore" in text and "base" in text, text
    assert "af continue" in text, text
    assert "rework" in text and "graph_fuel" in text, text
    assert f"af abort --run {run}" in text, text


def _notice(text: str, path: str, run: str) -> None:
    assert FLAG in text and path in text, text
    _exit_notice(text, run)


def test_the_verify_that_finds_it_says_the_flag_the_paths_and_the_way_out(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1(§6 M6): verify가 flag를 낸 `continue`의 stderr에 flag 이름·경로·출구(base 상태 복원, rework·graph_fuel 소비, 상한 뒤 abort)가 나온다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    _notice(facts["result"].stderr, PROFILE, facts["body"]["run"])
    assert FLAG not in facts["result"].stdout, facts["result"].stdout


def test_status_row_names_the_flag_the_paths_and_the_way_out(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1: `af status`의 run 행이 `verification_target_changed{paths, exit}`를 보인다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    rp, run = facts["rp"], facts["body"]["run"]
    result = sh.af(rp, "status", "--run", run)
    assert result.returncode == 0, result.stderr
    [row] = [r for r in sh.report(result)["runs"] if r["run"] == run]
    shown = row.get(FLAG)
    assert isinstance(shown, dict) and shown.get("paths") == [PROFILE], row
    _exit_notice(shown.get("exit", ""), run)


def test_verify_done_of_a_flagged_run_says_the_flag_on_stderr_and_keeps_its_stdout_contract(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1: `af verify-done`은 flag가 난 run에서 rc 2 `blocked`·`missing: [integrity]`를 그대로 내고 stderr에 flag 이름·경로·출구를 낸다(읽기 전용)."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    rp, body = facts["rp"], facts["body"]
    ledger = (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes()
    result = sh.af(rp, "verify-done", "--run", body["run"])
    assert result.returncode == 2, result.stdout + result.stderr
    out = json.loads(result.stdout)
    assert result.stdout.count("\n") == 1 and set(out) == {"run", "verdict", "decision", "missing"}, result.stdout
    assert out["verdict"] == "blocked" and out["missing"] == ["integrity"], out
    assert (vh.run_dir(rp, body) / "ledger.jsonl").read_bytes() == ledger
    _notice(result.stderr, PROFILE, body["run"])


def test_c_render_a_clean_run_shows_no_flag_anywhere(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 PR-1 대조군: flag가 없는 run은 status 행·continue·verify-done에 `verification_target_changed`가 없다."""
    facts = _scenario(af_bin, tmp_path, {".agent-flow/notes.md": "notes\n"})
    rp, body = facts["rp"], facts["body"]
    status = sh.af(rp, "status", "--run", body["run"])
    [row] = [r for r in sh.report(status)["runs"] if r["run"] == body["run"]]
    assert FLAG not in row and FLAG not in facts["result"].stderr
    done = sh.af(rp, "verify-done", "--run", body["run"])
    assert done.returncode == 0 and FLAG not in done.stderr, done.stdout + done.stderr


def test_s3_continue_notice_is_emitted_before_reviewer_error(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P1 S3: `continue`는 reviewer 호출 전에 안내를 출력하므로 reviewer가 오류를 내도 stderr 안내가 빠지지 않는다."""
    rp, body, env = _start(af_bin, tmp_path, tracked={PROFILE: rh.profile_yaml()})
    _commit(rp, body, {"flag.txt": "x\n", PROFILE: WEAKER})
    with fixture_step("block reviewer render write"):
        render_path = vh.run_dir(rp, body) / "render"
        shutil.rmtree(render_path)
        render_path.write_text("blocked", encoding="utf-8")
    result = vh.cont(rp, body, extra_env=env)
    assert result.returncode != 0, result.stdout + result.stderr
    _notice(result.stderr, PROFILE, body["run"])


def test_s3_dirty_latest_tree_clears_target_changed_render(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P1 S3: 최신 `evidence.tree`가 clean이 아니면 공통 렌더는 `verification_target_changed`를 표시하지 않는다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    rp, body, env = facts["rp"], facts["body"], facts["env"]
    with fixture_step("make int ws dirty"):
        (vh.ws(body) / "uncommitted.txt").write_text("dirty\n", encoding="utf-8")
    dirty_cont = vh.cont(rp, body, extra_env=env)
    assert FLAG not in dirty_cont.stderr, dirty_cont.stderr
    status = sh.af(rp, "status", "--run", body["run"])
    [row] = [r for r in sh.report(status)["runs"] if r["run"] == body["run"]]
    assert FLAG not in row, row
    done = sh.af(rp, "verify-done", "--run", body["run"])
    assert done.returncode == 2 and FLAG not in done.stderr, done.stderr


def test_c_aborted_flagged_run_shows_no_flag_anywhere(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 P1 S3 대조군: flag가 선 뒤 `af abort`한 run은 종료됐으므로 status 행과 `verify-done` stderr에 flag를 보이지 않는다."""
    facts = _scenario(af_bin, tmp_path, {PROFILE: WEAKER}, tracked={PROFILE: rh.profile_yaml()})
    rp, body = facts["rp"], facts["body"]
    with fixture_step("abort flagged run"):
        aborted = sh.af(rp, "abort", "--run", body["run"])
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    status = sh.af(rp, "status", "--run", body["run"])
    assert status.returncode == 0, status.stderr
    [row] = [r for r in sh.report(status)["runs"] if r["run"] == body["run"]]
    assert FLAG not in row, row
    done = sh.af(rp, "verify-done", "--run", body["run"])
    assert done.returncode == 2 and FLAG not in done.stderr, done.stderr
