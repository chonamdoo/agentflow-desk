"""Installation integrity, recovery and interruption guards (design §14.1
v2.10.4 — 설치 손상·부재 행 and install 중단 행; §32.6; packaging r1 §4.2·§5.1).

Every guard reproduces the attack or the interruption black-box:

* a missing installation runs only the self-handled and recovery verbs;
* ``abort`` (origin path) ends a run so that install is no longer refused —
  the guards never write ``aborted.json`` themselves;
* damaged records are left only through ``install --recover``;
* a hook whose installation does not verify never blocks the host;
* the journal is write-ahead (a real kill while the binary is written leaves
  the intent on disk) and a resumed install accepts {old, new} only;
* a file or parent directory changed between the plan and the write is
  never overwritten or written through. The change is injected by a host
  tool on ``PATH`` that the install itself runs during its last plan step
  (``claude --version``), so no test-only hook exists in the product.
"""

from __future__ import annotations

import hashlib
import json
import os
import resource
import shlex
import signal
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf

SKILL_MD = ".agent-flow/skills/agent-flow/SKILL.md"
TEMPLATE = ".agent-flow/templates/_shared/review/correctness.md"
BINARY_REL = ".git/agent-flow/kit/bin/af"


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "leader")


def _digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _variant(af_bin: Path, dest: Path, tag: bytes) -> Path:
    """A runnable origin whose bytes differ (trailing data after the ELF image)."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(af_bin.read_bytes() + b"\0" + tag)
    dest.chmod(0o755)
    return dest


def _plan_hook(tmp_path: Path, body: str) -> str:
    """A `claude` on PATH whose `--version` (run by install's last plan step) runs `body` once."""
    directory = tmp_path / "hostbin"
    directory.mkdir(exist_ok=True)
    marker = tmp_path / "plan-hook-ran"
    tool = directory / "claude"
    tool.write_text(f"#!/bin/sh\nif [ ! -e '{marker}' ]; then\n  : > '{marker}'\n{body}\nfi\necho '1.0.0 (Claude Code)'\n")
    tool.chmod(0o755)
    return f"{directory}:/usr/bin:/bin"


def _stale(leader: Path, rel: str) -> bytes:
    """Make `rel` look like an older kit's unedited copy so the next install upgrades it."""
    old = b"# an older kit's copy\n"
    (leader / rel).write_bytes(old)
    receipt = ih.receipt(leader)
    receipt["files"][rel] = _digest(old)
    (ih.kit_dir(leader) / "kit-assets.json").write_text(json.dumps(receipt))
    return old


# --- 1. a missing installation --------------------------------------------------

@pytest.mark.parametrize("args", (
    ["plan", "schema"], ["handoff", "schema"], ["kit", "assets", "--list"],
    ["replay", "--run", lf.run_id(1)], ["continue", "--run", lf.run_id(1)], ["frobnicate", "--x"],
    ["start"],
))
def test_missing_installation_refuses_everything_but_self_handled_and_recovery_verbs(
        af_bin: Path, leader: Path, home: Path, tmp_path: Path, args):
    """원장 해당 없음 — 설계 §14.1·§32.6(v2.10.4): 설치본 부재도 rc 2 "could not be found" — 자기 처리(status·abort·install·uninstall·doctor·--version·help·boundary) 밖은 실행하지 않는다."""
    lf.write_run(leader / ".git", lf.run_id(1), lf.base_run() + [lf.provider_error("c1")])
    outside = tmp_path / "outside"
    outside.mkdir()
    for cwd in (leader, outside):
        before = ih.tree_state(tmp_path)
        result = ih.run(af_bin, *args, cwd=cwd, home=home)
        assert result.returncode == 2, (cwd, result.stdout)
        assert result.stdout == ""
        assert "installation could not be found" in result.stderr
        assert ih.tree_state(tmp_path) == before


def test_missing_installation_still_runs_the_self_handled_and_recovery_verbs(af_bin: Path, leader: Path,
                                                                             home: Path):
    """원장 해당 없음 — 설계 §14.1(v2.10.4): 설치본 부재에서도 status·abort·install·--version·boundary는 origin 자기 코드로 동작한다."""
    assert ih.run(af_bin, "--version", cwd=leader, home=home).returncode == 0
    assert ih.run(af_bin, "boundary", "--dump-constants", cwd=leader, home=home).returncode == 0
    status = ih.run(af_bin, "status", cwd=leader, home=home)
    assert status.returncode == 0 and json.loads(status.stdout)["install"]["state"] == "missing"
    run = lf.run_id(2)
    lf.write_run(leader / ".git", run, lf.base_run())
    aborted = ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home)
    assert aborted.returncode == 0, aborted.stderr
    assert [r["type"] for r in lf.read_records(lf.run_dir(leader / ".git", run) / "ledger.jsonl")][-1] == "run.aborted"
    assert ih.install(af_bin, leader, home, "--help").returncode == 0


# --- 2. abort ---------------------------------------------------------------------

def test_abort_ends_a_live_run_with_run_aborted_and_releases_the_claim(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §6 `abort`·§20.2 PR 4·§32.6: 정상 ledger는 `run.aborted` append(CAS)·claim 해제 → install 차단 해소; 재실행은 멱등."""
    ih.ok_install(af_bin, leader, home)
    run = lf.run_id(3)
    ledger = lf.write_run(leader / ".git", run, lf.base_run())
    claim = leader / ".agent-flow" / "runs" / run / "active"
    claim.parent.mkdir(parents=True)
    claim.write_text("{}")
    assert ih.install(af_bin, leader, home).returncode == 2
    result = ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home,
                    extra_env={"CLAUDECODE": "1"})  # a host session: the human at the chat (§13 D-R15)
    assert result.returncode == 0, result.stderr
    body = json.loads(result.stdout)
    records = lf.read_records(ledger)
    assert body == {"run": run, "action": "recorded", "appended": [len(records)], "claim_released": True}
    assert records[-1]["type"] == "run.aborted"
    assert records[-1]["payload"]["authorized_by"]["kind"] == "human"
    assert records[-1]["payload"]["recorded_by"] == {"kind": "controller"}
    assert not claim.exists()
    replay = json.loads(ih.run(af_bin, "replay", "--run", run, cwd=leader, home=home).stdout)
    assert replay["final"] == {"decision": "wait", "on": "run_aborted"}
    ih.ok_install(af_bin, leader, home)
    again = ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home)
    assert again.returncode == 0 and json.loads(again.stdout)["action"] == "already_ended"
    assert len(lf.read_records(ledger)) == len(records)
    assert ih.run(af_bin, "abort", "--run", lf.run_id(77), cwd=leader, home=home).returncode == 2


def test_abort_of_a_damaged_ledger_archives_it_and_writes_the_terminal_marker(af_bin: Path, leader: Path,
                                                                               home: Path):
    """원장 해당 없음 — 설계 §14.1 ledger 손상 행·§32.6: `abort`는 손상 ledger를 수정하지 않고 원본 archive + `aborted.json{last_valid_hash}` + claim 해제 — 그 뒤 install이 통과한다."""
    run = lf.run_id(4)
    sealed = lf.seal(run, lf.base_run())
    ledger = lf.write_run(leader / ".git", run, lf.base_run())
    ledger.write_bytes(ledger.read_bytes() + b'{"broken": tru\n')
    original = ledger.read_bytes()
    claim = leader / ".agent-flow" / "runs" / run / "active"
    claim.parent.mkdir(parents=True)
    claim.write_text("{}")
    refused = ih.install(af_bin, leader, home)
    assert refused.returncode == 2 and f"active run {run}" in refused.stderr
    result = ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home)
    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout)["action"] == "marker_written"
    directory = lf.run_dir(leader / ".git", run)
    assert ledger.read_bytes() == original
    assert (directory / "ledger.corrupt.jsonl").read_bytes() == original
    marker = json.loads((directory / "aborted.json").read_text())
    assert marker["last_valid_hash"] == sealed[-1]["hash"] and marker["corrupt"] is True
    assert not claim.exists()
    ih.ok_install(af_bin, leader, home)
    again = ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home)
    assert json.loads(again.stdout)["action"] == "already_aborted"


# --- 3. install --recover ---------------------------------------------------------

@pytest.mark.parametrize("record,damage", (
    ("kit.json", b"{not json"),
    ("install.journal.json", b'{"generation": 1, "state": "started", "started": "t", "steps": [{"path": 1}]}'),
    ("kit-assets.json", b'{"version": 999, "generation": 1, "files": {}}'),
    ("kit-assets.json", b'{"version": 1, "generation": 1, "files": {".agent-flow/x": 7}}'),
))
def test_damaged_records_are_left_only_through_install_recover(af_bin: Path, leader: Path, home: Path,
                                                                record: str, damage: bytes):
    """원장 해당 없음 — 설계 §14.1(v2.10.4) `install --recover`·§32.6 strict receipt/journal: 손상은 빈 상태가 아니다 — 플래그 없으면 rc 2 + 안내·쓰기 0, `--recover`는 손상 기록을 `kit/corrupt-<n>/`로 보존하고 출처 불명 자산을 백업 뒤 교체·새 세대 commit."""
    ih.ok_install(af_bin, leader, home)
    edited = b"---\nname: agent-flow\n---\n# our edit\n"
    (leader / SKILL_MD).write_bytes(edited)
    (ih.kit_dir(leader) / record).write_bytes(damage)
    before = ih.tree_state(leader)
    refused = ih.install(af_bin, leader, home)
    assert refused.returncode == 2
    assert "af install --recover" in refused.stderr and record in refused.stderr
    assert ih.tree_state(leader) == before
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    assert status["install"]["state"] == "damaged"

    run = lf.run_id(5)
    lf.write_run(leader / ".git", run, lf.base_run())
    blocked = ih.install(af_bin, leader, home, "--recover")
    assert blocked.returncode == 2 and f"active run {run}" in blocked.stderr
    assert (ih.kit_dir(leader) / record).read_bytes() == damage
    assert not (ih.kit_dir(leader) / "corrupt-1").exists()
    assert ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home).returncode == 0

    result = ih.install(af_bin, leader, home, "--recover")
    assert result.returncode == 0, result.stdout + result.stderr
    kept = ih.kit_dir(leader) / "corrupt-1" / record
    assert kept.read_bytes() == damage
    kit = ih.kit_json(leader)
    assert kit["generation"] >= 2
    assert (leader / SKILL_MD).read_bytes() == (Path(__file__).resolve().parent.parent / "assets" / "skills" /
                                                "agent-flow" / "SKILL.md").read_bytes()
    backups = [p for p in (leader / ".agent-flow" / "backups").rglob("*") if p.is_file()]
    assert edited in [p.read_bytes() for p in backups]
    assert json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)["install"]["state"] == "installed"
    ih.ok_install(af_bin, leader, home)


# --- 4. hooks never block the host -------------------------------------------------

@pytest.mark.parametrize("damage", ("kit_json", "binary_bytes", "binary_mode", "kit_removed"))
def test_hook_never_blocks_the_host_when_the_installation_does_not_verify(af_bin: Path, leader: Path,
                                                                          home: Path, damage: str):
    """원장 해당 없음 — 설계 §14.1(v2.10.4)·#203: hook은 무결성 실패 시 판정 없이 exit 0 + stderr 1줄(rc 2 금지), 표면은 `status`의 `hook_integrity`."""
    ih.ok_install(af_bin, leader, home)
    commands = [c for _, c in ih.managed_commands(ih.claude_settings(leader))]
    binary = ih.installed_binary(leader)
    if damage == "kit_json":
        (ih.kit_dir(leader) / "kit.json").write_text("{")
    elif damage == "binary_bytes":
        binary.write_bytes(binary.read_bytes() + b"\0")
    elif damage == "binary_mode":
        binary.chmod(0o775)
    else:
        os.unlink(ih.kit_dir(leader) / "kit.json")
    for command in commands:
        result = subprocess.run(command, shell=True, cwd=leader, env=ih.env(home),
                                input='{"tool_name": "Bash"}', capture_output=True, text=True, timeout=30)
        assert result.returncode == 0, (command, result.stderr)
        assert result.stdout == ""
        lines = result.stderr.splitlines()
        assert len(lines) == 1 and "no judgement" in lines[0], result.stderr
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    if damage == "kit_removed":
        assert status["install"]["state"] == "missing"
    else:
        assert status["install"]["hook_integrity"]["state"] == "failed"


def test_registration_digest_covers_matcher_and_hook_options(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §32.6: 등록 digest는 managed 항목 전체(event·matcher·type·command·placement·옵션)의 정규화 투영 — matcher만 바꿔도 `hook_integrity` 실패, 비관리 키는 무관."""
    ih.ok_install(af_bin, leader, home)
    path = leader / ".claude" / "settings.local.json"
    status = lambda: json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)["install"]["hook_integrity"]
    assert status() == {"state": "ok"}
    body = ih.claude_settings(leader)
    body["permissions"] = {"allow": ["Bash(ls:*)"]}
    body["hooks"].setdefault("Stop", []).append({"hooks": [{"type": "command", "command": "echo user"}]})
    path.write_text(json.dumps(body))
    assert status() == {"state": "ok"}
    for change in ("matcher", "timeout"):
        broken = ih.claude_settings(leader)
        if change == "matcher":
            broken["hooks"]["PreToolUse"][-1]["matcher"] = "Read"
        else:
            broken["hooks"]["PostToolUse"][-1]["hooks"][0]["timeout"] = 1
        path.write_text(json.dumps(broken))
        assert status()["state"] == "failed", change
        ih.ok_install(af_bin, leader, home)
        assert status() == {"state": "ok"}, change


# --- 5. write-ahead journal ----------------------------------------------------------

def _limited(limit: int):
    def apply():
        resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))
    return apply


@pytest.mark.parametrize("upgrade", (False, True), ids=("first-install", "upgrade"))
def test_install_killed_while_writing_the_binary_left_its_intent_and_resumes(af_bin: Path, leader: Path,
                                                                             home: Path, tmp_path: Path,
                                                                             upgrade: bool):
    """원장 해당 없음 — 설계 §14.1 install 중단 행(v2.10.4 write-ahead): 바이너리 쓰기 도중 실제 kill(SIGXFSZ) 뒤 journal에 `{path, old, new}` 의도가 이미 있고, 다른 origin의 다음 install이 같은 세대로 재개한다."""
    first = _variant(af_bin, tmp_path / "a" / "af", b"A")
    second = _variant(af_bin, tmp_path / "b" / "af", b"B")
    third = _variant(af_bin, tmp_path / "c" / "af", b"C")
    if upgrade:
        ih.ok_install(first, leader, home)
    killed = subprocess.run([str(second), "install"], cwd=leader, env=ih.env(home), capture_output=True,
                            text=True, timeout=60, preexec_fn=_limited(1 << 20))
    assert killed.returncode == -signal.SIGXFSZ, killed
    journal = json.loads((ih.kit_dir(leader) / "install.journal.json").read_text())
    assert journal["state"] == "started"
    intents = [s for s in journal["steps"] if s["path"] == BINARY_REL]
    assert intents and intents[-1]["new_digest"] == _digest(second.read_bytes())
    assert intents[-1]["old_digest"] == (_digest(first.read_bytes()) if upgrade else None)
    result = ih.ok_install(third, leader, home)
    assert f"resuming install generation {journal['generation']}" in result.stdout
    assert ih.installed_binary(leader).read_bytes() == third.read_bytes()
    assert ih.kit_json(leader)["generation"] == journal["generation"]


@pytest.mark.parametrize("upgrade", (False, True), ids=("first-install", "upgrade"))
def test_binary_renamed_before_the_commit_is_accepted_only_through_its_journal_intent(
        af_bin: Path, leader: Path, home: Path, tmp_path: Path, upgrade: bool):
    """원장 해당 없음 — 설계 §14.1(v2.10.4): rename 뒤·commit 전 중단(바이너리 = 새 바이트, kit.json = 이전/없음)은 journal 의도 {old,new}로만 정상 — 의도 없는 다른 바이트는 여전히 쓰기 전 거부."""
    first = _variant(af_bin, tmp_path / "a" / "af", b"A")
    second = _variant(af_bin, tmp_path / "b" / "af", b"B")
    third = _variant(af_bin, tmp_path / "c" / "af", b"C")
    generation = 1
    if upgrade:
        ih.ok_install(first, leader, home)
        generation = 2
    binary = ih.installed_binary(leader)
    binary.parent.mkdir(parents=True, exist_ok=True)
    journal_path = ih.kit_dir(leader) / "install.journal.json"
    binary.write_bytes(second.read_bytes())
    binary.chmod(0o755)
    without_intent = {"generation": generation, "state": "started", "started": "t", "steps": []}
    journal_path.write_text(json.dumps(without_intent))
    lock = (".git/agent-flow/install.lock",)
    before = ih.tree_state(leader, skip=lock)
    refused = ih.install(third, leader, home)
    assert refused.returncode == 2 and "managed binary differs from the record" in refused.stderr
    assert ih.tree_state(leader, skip=lock) == before
    with_intent = dict(without_intent, steps=[{
        "path": BINARY_REL, "old_digest": _digest(first.read_bytes()) if upgrade else None,
        "new_digest": _digest(second.read_bytes())}])
    journal_path.write_text(json.dumps(with_intent))
    ih.ok_install(third, leader, home)
    assert binary.read_bytes() == third.read_bytes()
    assert ih.kit_json(leader)["generation"] == generation


def test_resume_keeps_a_user_edit_made_after_the_crash(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §14.1(v2.10.4)·#226: 재개는 현재 digest ∈ {old, new}만 자기 것으로 본다 — 그 밖은 사용자 편집으로 보존."""
    ih.ok_install(af_bin, leader, home)
    old = _stale(leader, SKILL_MD)
    shipped = (Path(__file__).resolve().parent.parent / "assets" / "skills" / "agent-flow" / "SKILL.md").read_bytes()
    journal_path = ih.kit_dir(leader) / "install.journal.json"
    journal_path.write_text(json.dumps({"generation": 2, "state": "started", "started": "t", "steps": [
        {"path": SKILL_MD, "old_digest": _digest(old), "new_digest": _digest(shipped)}]}))
    (leader / SKILL_MD).write_bytes(b"# edited after the crash\n")
    result = ih.ok_install(af_bin, leader, home)
    assert (leader / SKILL_MD).read_bytes() == b"# edited after the crash\n"
    assert f"skipped (user-modified): {SKILL_MD}" in result.stdout


# --- 6·7. changes between plan and write ---------------------------------------------

def test_an_asset_edited_between_plan_and_write_is_never_overwritten(af_bin: Path, leader: Path, home: Path,
                                                                     tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1(v2.10.4) 쓰기 직전 재확인·#156·#157: 계획 뒤 사용자 편집된 자산은 쓰지 않고 rc 2 — 백업 없는 소실 0, 재실행은 편집을 보존."""
    ih.ok_install(af_bin, leader, home)
    _stale(leader, SKILL_MD)
    target = leader / SKILL_MD
    path = _plan_hook(tmp_path, f"printf '# edited during install\\n' > {shlex.quote(str(target))}")
    result = ih.install(af_bin, leader, home, path=path)
    assert result.returncode == 2, result.stdout + result.stderr
    assert "changed since the plan" in result.stderr
    assert target.read_bytes() == b"# edited during install\n"
    again = ih.ok_install(af_bin, leader, home, path=path)
    assert target.read_bytes() == b"# edited during install\n"
    assert f"skipped (user-modified): {SKILL_MD}" in again.stdout


def test_host_settings_edited_between_plan_and_write_are_never_overwritten(af_bin: Path, leader: Path, home: Path,
                                                                          tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1(v2.10.4)·#42: 계획 뒤 바뀐 `.claude/settings.local.json`은 덮지 않는다(rc 2); 재실행은 사용자 hook을 보존한다."""
    ih.ok_install(af_bin, leader, home)
    settings = leader / ".claude" / "settings.local.json"
    user = {"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "echo user"}]}]}}
    path = _plan_hook(tmp_path, f"printf '%s' {shlex.quote(json.dumps(user))} > {shlex.quote(str(settings))}")
    result = ih.install(af_bin, leader, home, "--no-hooks", path=path)
    assert result.returncode == 2, result.stdout + result.stderr
    assert "changed since the plan" in result.stderr
    assert json.loads(settings.read_text()) == user
    ih.ok_install(af_bin, leader, home, "--no-hooks", path=path)
    assert json.loads(settings.read_text())["hooks"]["Stop"] == user["hooks"]["Stop"]


def test_a_parent_swapped_for_a_symlink_after_the_plan_is_never_written_through(af_bin: Path, leader: Path,
                                                                               home: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1·§5.1(7)(v2.10.4) dir fd 결속: 계획 뒤 부모 디렉터리를 외부 symlink로 바꿔도 쓰기는 따라가지 않는다(rc≠0, 외부 쓰기 0)."""
    ih.ok_install(af_bin, leader, home)
    _stale(leader, TEMPLATE)
    review = leader / TEMPLATE
    review = review.parent
    outside = tmp_path / "outside"
    outside.mkdir()
    swap = (f"mv {shlex.quote(str(review))} {shlex.quote(str(review))}.planned && "
            f"ln -s {shlex.quote(str(outside))} {shlex.quote(str(review))}")
    result = ih.install(af_bin, leader, home, path=_plan_hook(tmp_path, swap))
    assert result.returncode != 0, result.stdout
    assert "symlink" in result.stderr
    assert list(outside.iterdir()) == []


# --- 8. the installed binary called directly ---------------------------------------

@pytest.mark.parametrize("damage", ("bytes", "mode"))
def test_installed_binary_called_directly_verifies_its_own_fd(af_bin: Path, leader: Path, home: Path, damage: str):
    """원장 해당 없음 — 설계 §14.1(v2.10.4): 설치본 직접 호출도 같은 fd 검증(inode·소유자·mode·digest·kit.json schema) — 실패하면 복구 동사만."""
    ih.ok_install(af_bin, leader, home)
    binary = ih.installed_binary(leader)
    if damage == "bytes":
        binary.write_bytes(binary.read_bytes() + b"\0")
    else:
        binary.chmod(0o775)
    link = leader / ".agent-flow" / "bin" / "af"
    for args in (("kit", "assets", "--list"), ("plan", "schema"), ("replay", "--run", lf.run_id(1))):
        result = ih.run(link, *args, cwd=leader, home=home)
        assert result.returncode == 2, args
        assert "installation could not be verified" in result.stderr
    status = ih.run(link, "status", cwd=leader, home=home)
    assert status.returncode == 0, status.stderr
    assert json.loads(status.stdout)["install"]["binary"] == "mismatch"


def test_host_flag_names_a_registering_host_on_every_hook(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 §4.2·§32.6를 설계 §32.x `feat/1b-codex-omp-adapters`가 바꿈: Codex·OMP·Pi 명령은 guard까지 전부 `--host <h>`를 싣고 Claude guard만 flag가 없다 — 그래서 모든 hook이 `--host claude|codex|omp|pi`를 받고, 그 밖의 값(`generic`·모르는 이름)은 usage rc 2다."""
    ih.ok_install(af_bin, leader, home)
    binary = ih.installed_binary(leader)
    for name in ("spool-command-run", "bind-host-worktree", "guard-host-worktree", "guard-protected-branch",
                 "worktree-tripwire", "session-render", "session-compacting", "comment-checker", "stop-gate"):
        assert ih.run(binary, "hook", name, cwd=leader, home=home, stdin="{}").returncode == 0
        for host in ("claude", "codex", "omp", "pi"):
            result = ih.run(binary, "hook", name, "--host", host, cwd=leader, home=home, stdin="{}")
            assert result.returncode == 0 and result.stdout == "", (name, host)
        for bad in ("generic", "vim", "Claude"):
            result = ih.run(binary, "hook", name, "--host", bad, cwd=leader, home=home, stdin="{}")
            assert result.returncode == 2 and result.stdout == "", (name, bad)


# --- 10. install delegation ------------------------------------------------------------

def test_install_delegation_refuses_a_changed_or_older_origin(af_bin: Path, leader: Path, home: Path,
                                                             tmp_path: Path):
    """원장 #368 — 유지(위임 전 kit origin 검증: `kit_origin{kind, path, version, sha256}` — 바이트가 바뀌었거나 버전이 설치본보다 낮으면 거부·쓰기 0)."""
    origin = ih.copy_binary(af_bin, tmp_path / "share" / "agent-flow" / "versions" / "9.9.9" / "af")
    ih.ok_install(origin, leader, home)
    kit = ih.kit_json(leader)
    assert kit["kit_origin"]["version"] == kit["kit"]["version"]
    link = leader / ".agent-flow" / "bin" / "af"
    original = origin.read_bytes()
    origin.write_bytes(original + b"\0")
    before = ih.tree_state(leader)
    changed = ih.run(link, "install", cwd=leader, home=home)
    assert changed.returncode == 2 and "no longer holds the recorded bytes" in changed.stderr
    assert ih.tree_state(leader) == before
    origin.write_bytes(original)
    record = ih.kit_json(leader)
    record["kit_origin"]["version"] = "0.0.1"
    (ih.kit_dir(leader) / "kit.json").write_text(json.dumps(record))
    before = ih.tree_state(leader)
    older = ih.run(link, "install", cwd=leader, home=home)
    assert older.returncode == 2 and "older than the installed kit" in older.stderr
    assert ih.tree_state(leader) == before


# --- 11–17. strict formats and recorded provenance ------------------------------------

def test_exclude_block_damage_and_user_lines_are_handled_byte_exact(af_bin: Path, leader: Path, home: Path):
    """원장 #270 — 유지(블록 안 부정 패턴은 항상 보존, 사용자 줄이 kit 부정 패턴을 무력화하면 진단, END 부재는 손상 rc 2 — 빈 블록으로 읽지 않음, CRLF·비UTF-8 사용자 바이트 보존)."""
    exclude = leader / ".git" / "info" / "exclude"
    exclude.parent.mkdir(exist_ok=True)
    user = b"# user\r\n!/.agent-flow/team.yaml\n\xff\xfe raw\n"
    exclude.write_bytes(user)
    ih.ok_install(af_bin, leader, home)
    assert exclude.read_bytes().startswith(user)
    (leader / ".agent-flow" / "team.yaml").write_text("schema: 1\n")
    assert ih.git(leader, "status", "--porcelain", "--untracked-files=all") == "?? .agent-flow/team.yaml"

    exclude.write_bytes(b"/.agent-flow/\n" + exclude.read_bytes()[len(user):])
    result = ih.ok_install(af_bin, leader, home)
    assert "exclude hides a team-tracked path" in result.stdout and ".agent-flow/team.yaml" in result.stdout

    text = exclude.read_bytes()
    damaged = text.replace(b"# <<< agent-flow\n", b"")
    exclude.write_bytes(damaged)
    before = ih.tree_state(leader)
    refused = ih.install(af_bin, leader, home)
    assert refused.returncode == 2 and "end marker" in refused.stderr
    assert ih.tree_state(leader) == before


def test_settings_format_errors_are_found_by_the_plan_before_any_write(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — packaging r1 §5.1(6): settings.local.json 형식 오류(`hooks`가 객체 아님 등)는 계획 단계에서 — 바이너리·자산 쓰기 0."""
    settings = leader / ".claude" / "settings.local.json"
    settings.parent.mkdir()
    for bad in ('{"hooks": []}', '{"hooks": {"PreToolUse": {}}}', "[1]"):
        settings.write_text(bad)
        before = ih.tree_state(leader, skip=(".git/agent-flow",))
        result = ih.install(af_bin, leader, home)
        assert result.returncode == 2, bad
        assert "nothing was written" in result.stderr
        assert not ih.kit_dir(leader).exists() and not (leader / ".agent-flow").exists()
        assert ih.tree_state(leader, skip=(".git/agent-flow",)) == before


def test_toolchain_candidates_run_and_are_pinned_by_their_canonical_path(af_bin: Path, leader: Path, home: Path,
                                                                         tmp_path: Path):
    """원장 #200 — 유지(검사한 경로 = 실행·기록한 경로: symlink 후보는 정규화한 실경로로 실행하고 pin한다)."""
    real = tmp_path / "real" / "claude-1.2.3"
    real.parent.mkdir()
    real.write_text("#!/bin/sh\necho '1.2.3 (Claude Code)'\n")
    real.chmod(0o755)
    links = tmp_path / "links"
    links.mkdir()
    (links / "claude").symlink_to(real)
    ih.ok_install(af_bin, leader, home, path=f"{links}:/usr/bin:/bin")
    assert ih.kit_json(leader)["providers"]["claude"]["path"] == str(real.resolve())


def test_kit_json_records_build_provenance_and_the_origin_version(af_bin: Path, leader: Path, home: Path,
                                                                  repo: Path):
    """원장 해당 없음 — 설계 §32.6: `kit.build`는 빌드 내장 provenance(없으면 `null` 명시, 생략 금지), `kit_origin.version` 기록."""
    from release_helpers import workspace_version

    ih.ok_install(af_bin, leader, home)
    kit = ih.kit_json(leader)
    assert set(kit["kit"]["build"]) == {"commit", "rustc"}
    assert kit["kit"]["build"]["rustc"] is None or kit["kit"]["build"]["rustc"].startswith("rustc ")
    commit = kit["kit"]["build"]["commit"]
    assert commit is None or (len(commit) == 40 and all(c in "0123456789abcdef" for c in commit.lower()))
    assert kit["kit_origin"]["version"] == workspace_version(repo)


# --- review round 2 (Codex re-review) -----------------------------------------------

def _allocated(path: Path, ws: str) -> dict:
    return lf.rec("ws.allocated", {"ws": ws, "kind": "integration", "path": str(path), "branch": f"af/{ws}",
                                   "base_oid": lf.SHA_A})


def test_abort_from_a_linked_checkout_reaches_only_the_run_of_that_checkout(af_bin: Path, leader: Path,
                                                                            home: Path, tmp_path: Path):
    """원장 #371 — 유지(linked checkout의 abort는 ledger가 그 checkout에 배정한 자기 run만; 다른 run·고아 claim은 쓰기 0 rc 2 — #372·INV-8; 저장소 전체 대상은 leader에서만)."""
    ih.ok_install(af_bin, leader, home)
    wt_a = ih.linked_worktree(leader, tmp_path / "int-a", "wt-a").resolve()
    run_a, run_b, orphan = lf.run_id(11), lf.run_id(12), lf.run_id(13)
    ledger_a = lf.write_run(leader / ".git", run_a, lf.base_run() + [_allocated(wt_a, "int-a")])
    ledger_b = lf.write_run(leader / ".git", run_b, lf.base_run() + [_allocated(tmp_path / "int-b", "int-b")])
    claims = {}
    for run in (run_a, run_b, orphan):
        claims[run] = leader / ".agent-flow" / "runs" / run / "active"
        claims[run].parent.mkdir(parents=True)
        claims[run].write_text("{}")
    before = ih.tree_state(leader)
    for run in (run_b, orphan):
        refused = ih.run(af_bin, "abort", "--run", run, cwd=wt_a, home=home)
        assert refused.returncode == 2, refused.stdout
        assert "not the run of this checkout" in refused.stderr
        assert ih.tree_state(leader) == before
    own = ih.run(af_bin, "abort", "--run", run_a, cwd=wt_a, home=home)
    assert own.returncode == 0, own.stderr
    assert lf.read_records(ledger_a)[-1]["type"] == "run.aborted" and not claims[run_a].exists()
    assert lf.read_records(ledger_b)[-1]["type"] != "run.aborted" and claims[run_b].exists()
    for run in (run_b, orphan):
        assert ih.run(af_bin, "abort", "--run", run, cwd=leader, home=home).returncode == 0
        assert not claims[run].exists()


def test_concurrent_aborts_record_once_and_both_succeed(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §6 `abort`(multi r1 멱등): claim 해제는 ledger lock 아래 run 종료와 직렬화 — 동시 abort 두 개는 레코드 1건·둘 다 rc 0."""
    ih.ok_install(af_bin, leader, home)
    for i in range(5):
        run = lf.run_id(20 + i)
        ledger = lf.write_run(leader / ".git", run, lf.base_run())
        claim = leader / ".agent-flow" / "runs" / run / "active"
        claim.parent.mkdir(parents=True)
        claim.write_text("{}")
        procs = [subprocess.Popen([str(af_bin), "abort", "--run", run], cwd=leader, env=ih.env(home),
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for _ in range(2)]
        results = [p.communicate(timeout=60) + (p.returncode,) for p in procs]
        assert [r[2] for r in results] == [0, 0], results
        actions = sorted(json.loads(r[0])["action"] for r in results)
        assert actions == ["already_ended", "recorded"], actions
        assert [r["type"] for r in lf.read_records(ledger)].count("run.aborted") == 1
        assert not claim.exists()


def _kill_install_at_plan_end(tmp_path: Path) -> str:
    """A host tool that SIGKILLs the running install when its last plan step runs it."""
    return _plan_hook(tmp_path, "kill -KILL $PPID")


def test_recover_killed_after_moving_the_records_resumes_the_same_recovery(af_bin: Path, leader: Path,
                                                                           home: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §14.1·§32.6(v2.10.4): recover는 첫 이동 전에 복구 세대·archive를 기록(write-ahead) — 이동 직후 실제 kill 뒤 일반 install은 rc 2, `--recover` 재실행이 같은 복구를 재개(같은 archive, 백업 덮어쓰기 없음)."""
    ih.ok_install(af_bin, leader, home)
    edited = b"---\nname: agent-flow\n---\n# edited before the damage\n"
    (leader / SKILL_MD).write_bytes(edited)
    earlier = leader / ".agent-flow" / "backups" / "2" / "skills" / "agent-flow" / "SKILL.md"
    earlier.parent.mkdir(parents=True)
    earlier.write_bytes(b"# an earlier backup of generation 2\n")
    damaged = b"{damaged"
    (ih.kit_dir(leader) / "kit.json").write_bytes(damaged)
    killed = ih.install(af_bin, leader, home, "--recover", path=_kill_install_at_plan_end(tmp_path))
    assert killed.returncode == -signal.SIGKILL, killed
    assert (ih.kit_dir(leader) / "corrupt-1" / "kit.json").read_bytes() == damaged
    assert (ih.kit_dir(leader) / "recover.json").is_file()
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)
    assert status["install"]["state"] == "recovery_pending"
    plain = ih.install(af_bin, leader, home)
    assert plain.returncode == 2 and "af install --recover" in plain.stderr
    result = ih.install(af_bin, leader, home, "--recover")
    assert result.returncode == 0, result.stdout + result.stderr
    assert not (ih.kit_dir(leader) / "recover.json").exists()
    assert not (ih.kit_dir(leader) / "corrupt-2").exists()
    assert ih.kit_json(leader)["generation"] == 2
    assert earlier.read_bytes() == b"# an earlier backup of generation 2\n"
    backups = [p.read_bytes() for p in (leader / ".agent-flow" / "backups").rglob("*") if p.is_file()]
    assert edited in backups
    assert json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)["install"]["state"] == "installed"


def test_recover_after_a_failed_toolchain_plan_resumes_the_same_recovery(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — 설계 §32.6: 이동 뒤 계획 실패(toolchain 후보 거부)로 끝난 recover도 재실행이 같은 복구를 재개한다(세대·archive 유지)."""
    ih.ok_install(af_bin, leader, home)
    (ih.kit_dir(leader) / "kit-assets.json").write_bytes(b'{"version": 7}')
    inside = leader / "tools" / "git"
    inside.parent.mkdir()
    inside.write_text("#!/bin/sh\necho fake\n")
    inside.chmod(0o755)
    failed = ih.install(af_bin, leader, home, "--recover", "--toolchain", f"git={inside}")
    assert failed.returncode == 2 and "inside" in failed.stderr
    recovery = json.loads((ih.kit_dir(leader) / "recover.json").read_text())
    assert recovery["archive"] == "corrupt-1" and recovery["generation"] == 2
    result = ih.install(af_bin, leader, home, "--recover")
    assert result.returncode == 0, result.stdout + result.stderr
    assert ih.kit_json(leader)["generation"] == 2
    assert (ih.kit_dir(leader) / "corrupt-1" / "kit-assets.json").read_bytes() == b'{"version": 7}'
    assert not (ih.kit_dir(leader) / "corrupt-2").exists()


@pytest.mark.parametrize("damage", ("bytes", "mode", "owner"))
def test_a_damaged_binary_alone_is_restored_by_recover(af_bin: Path, leader: Path, home: Path, damage: str):
    """원장 해당 없음 — 설계 §14.1·§32.6: 기록은 정상이고 설치 바이너리만 손상(digest·mode·owner)이어도 `--recover` 대상 — 같은 바이트라도 mode·owner를 복원하고, commit 전에 verify_binary와 같은 검증을 통과한다."""
    ih.ok_install(af_bin, leader, home)
    binary = ih.installed_binary(leader)
    if damage == "bytes":
        binary.write_bytes(binary.read_bytes() + b"\0")
    elif damage == "mode":
        binary.chmod(0o775)
    else:
        if os.geteuid() != 0:
            # Giving a file away needs CAP_CHOWN; an unprivileged runner cannot
            # stage this damage (the bytes and mode cases still run there).
            pytest.skip("staging a foreign owner needs root (CAP_CHOWN)")
        os.chown(binary, 4242, -1)
    refused = ih.install(af_bin, leader, home)
    assert refused.returncode == 2 and "--recover" in refused.stderr
    ih.ok_install(af_bin, leader, home, "--recover")
    status = json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)["install"]
    assert status["binary"] == "verified" and status["hook_integrity"] == {"state": "ok"}
    st = binary.stat()
    assert st.st_mode & 0o777 == 0o755 and st.st_uid == os.geteuid()
    assert binary.read_bytes() == af_bin.read_bytes()


def test_a_forged_journal_intent_never_proves_ownership(af_bin: Path, leader: Path, home: Path):
    """원장 #157 — 유지(세탁 금지: journal 의도는 허용 경로·세대 관계·이 origin의 내장 자산 digest일 때만 소유 증명 — 위조 의도로 사용자 편집을 백업 없이 덮지 않는다)."""
    ih.ok_install(af_bin, leader, home)
    edit = b"# the user's edit\n"
    (leader / SKILL_MD).write_bytes(edit)
    journal = ih.kit_dir(leader) / "install.journal.json"
    receipt_digest = ih.receipt(leader)["files"][SKILL_MD]
    journal.write_text(json.dumps({"generation": 2, "state": "started", "started": "t", "steps": [
        {"path": SKILL_MD, "old_digest": receipt_digest, "new_digest": _digest(edit)}]}))
    ih.ok_install(af_bin, leader, home)
    backups_dir = leader / ".agent-flow" / "backups"
    backups = [p.read_bytes() for p in backups_dir.rglob("*") if p.is_file()] if backups_dir.exists() else []
    assert (leader / SKILL_MD).read_bytes() == edit or edit in backups

    binary = ih.installed_binary(leader)
    planted = binary.read_bytes() + b"\0planted"
    binary.write_bytes(planted)
    journal.write_text(json.dumps({"generation": 99, "state": "started", "started": "t", "steps": [
        {"path": BINARY_REL, "old_digest": None, "new_digest": _digest(planted)}]}))
    refused = ih.install(af_bin, leader, home)
    assert refused.returncode == 2 and "managed binary differs from the record" in refused.stderr
    assert "ignoring an unfinished journal of generation 99" in refused.stdout
    assert binary.read_bytes() == planted


def test_staging_leftovers_of_a_killed_install_are_removed_by_the_next_install(af_bin: Path, leader: Path,
                                                                               home: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.6: 실제 kill(RLIMIT_FSIZE) 뒤 남은 `*.af-staging.*`는 다음 install이 lease 아래에서 정리한다(이름 패턴·위치로 확정되는 것만)."""
    origin = _variant(af_bin, tmp_path / "b" / "af", b"B")
    killed = subprocess.run([str(origin), "install"], cwd=leader, env=ih.env(home), capture_output=True,
                            text=True, timeout=60, preexec_fn=_limited(1 << 20))
    assert killed.returncode == -signal.SIGXFSZ
    leftovers = [p for p in leader.rglob("*") if ".af-staging." in p.name]
    assert leftovers
    lookalike = leader / ".agent-flow" / "notes.af-staging.txt"
    lookalike.parent.mkdir(parents=True, exist_ok=True)
    lookalike.write_text("mine")
    result = ih.ok_install(af_bin, leader, home)
    assert [p for p in leader.rglob("*") if ".af-staging." in p.name] == [lookalike]
    assert "removed staging leftover" in result.stdout
