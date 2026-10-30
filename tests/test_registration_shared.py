"""`install --registration local|shared` — the portable Claude registration (design §32.x
`feat/1b-multi` 1; multi r1 U2 (5)(6), D-H4, §8 공격면 "이식형은 치환 전 문자열 + 치환 후 inode").

A shared registration puts the managed hooks into the tracked `.claude/settings.json` as
`"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af hook <name>` — no machine value — and a clone's Claude
registration is exactly one file. Integrity judges the pre-substitution string and the
post-substitution inode (the `.agent-flow/bin/af` link must resolve to the installed binary).

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import conformance_ld as cl
import install_helpers as ih
import ledger_fixture as lf

SHARED = Path(".claude") / "settings.json"
LOCAL = Path(".claude") / "settings.local.json"
PORTABLE = "$CLAUDE_PROJECT_DIR/.agent-flow/bin/af"


def _leader(tmp_path: Path, name: str = "leader") -> tuple[Path, Path]:
    home = tmp_path / f"home-{name}"
    home.mkdir()
    leader = lf.make_repo(tmp_path / name)
    (leader / "README.md").write_text("base\n")
    ih.git(leader, "add", "README.md")
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "readme")
    return leader, home


def _settings(leader: Path, rel: Path) -> dict:
    return json.loads((leader / rel).read_text("utf-8"))


def _managed(settings: dict) -> list[tuple[str, list[str]]]:
    out = []
    for event, command in ih.managed_commands(settings):
        words = shlex.split(command)
        if len(words) >= 2 and words[1] == "hook":
            out.append((event, words))
    return out


def _integrity(af_bin: Path, leader: Path, home: Path) -> dict:
    result = ih.run(af_bin, "status", cwd=leader, home=home)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout.splitlines()[0])["install"]["hook_integrity"]


def _commit(leader: Path, *paths: str, message: str = "share") -> None:
    ih.git(leader, "add", "-f", *paths)
    ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", message)


def test_portable_registration_resolves_to_the_kit_inode(af_bin: Path, tmp_path: Path):
    """원장 #100·#372·#177 — 유지(managed 정규형 비교; 이식형은 치환 전 문자열 + 치환 후 inode — `.agent-flow/bin/af`가 설치 바이너리 inode로 풀리지 않으면 같은 바이트의 사본이어도 위반; 등록에 기계 값 0) — 설계 §32.x `feat/1b-multi` 1·§19 1b guard."""
    a, home_a = _leader(tmp_path, "a")
    b, home_b = _leader(tmp_path, "b")
    for leader, home in ((a, home_a), (b, home_b)):
        result = ih.ok_install(af_bin, leader, home, "--registration", "shared")
        assert "registered (shared): .claude/settings.json" in result.stdout
    # The same bytes in every clone: no absolute path, no user or machine value.
    assert (a / SHARED).read_bytes() == (b / SHARED).read_bytes()
    text = (a / SHARED).read_text("utf-8")
    assert str(a) not in text and str(tmp_path) not in text and ".git/agent-flow/kit" not in text
    managed = _managed(_settings(a, SHARED))
    assert managed and all(words[0] == PORTABLE for _, words in managed)
    assert {words[2] for _, words in managed} == {
        "bind-host-worktree", "comment-checker", "guard-host-worktree", "guard-protected-branch",
        "session-compacting", "session-render", "spool-command-run", "stop-gate", "worktree-tripwire"}
    # One file per clone: the local file holds no managed entry.
    assert not (a / LOCAL).exists() or _managed(_settings(a, LOCAL)) == []
    reg = ih.kit_json(a)["host_registrations"]["claude"]
    assert reg["file"] == ".claude/settings.json" and reg["registration"] == "shared" and len(reg["digest"]) == 64
    assert _integrity(af_bin, a, home_a) == {"state": "ok"}

    link = a / ".agent-flow" / "bin" / "af"
    target = os.readlink(link)
    # Post-substitution: a byte-identical copy is not the installed inode.
    link.unlink()
    shutil.copy2(ih.installed_binary(a), link)
    bad = _integrity(af_bin, a, home_a)
    assert bad["state"] == "failed" and any(".agent-flow/bin/af" in d for d in bad["detail"]), bad
    link.unlink()
    other = tmp_path / "other-af"
    shutil.copy2(ih.installed_binary(a), other)
    link.symlink_to(other)
    assert _integrity(af_bin, a, home_a)["state"] == "failed"
    link.unlink()
    assert _integrity(af_bin, a, home_a)["state"] == "failed"
    link.symlink_to(target)
    assert _integrity(af_bin, a, home_a) == {"state": "ok"}
    # Pre-substitution: a command that only resolves to the same inode is not the managed string.
    body = _settings(a, SHARED)
    for blocks in body["hooks"].values():
        for block in blocks:
            for item in block["hooks"]:
                item["command"] = item["command"].replace(
                    '"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/af', '"$CLAUDE_PROJECT_DIR"/.agent-flow/bin/../bin/af')
    (a / SHARED).write_text(json.dumps(body))
    assert _integrity(af_bin, a, home_a)["state"] == "failed"


def test_shared_registration_commands_reach_binding_and_spool(af_bin: Path, tmp_path: Path):
    """원장 #42·#195 — 유지(cwd 독립 명령·matcher 정확 일치; 무발화는 설치 → 발화 → spool 도착으로 본다) — 설계 §32.x `feat/1b-multi` 1: C20 L-D의 shared 행 — 이식형 명령을 host처럼 `CLAUDE_PROJECT_DIR=<leader>`로 실행하면 bind가 binding을, spool이 ws spool 레코드를 남긴다."""
    home = tmp_path / "home"
    home.mkdir()
    leader = lf.make_repo(tmp_path / "leader")
    repo = bh.Repo(tmp=tmp_path, home=home, leader=leader, af_bin=af_bin)
    repo.commit(leader, "README.md", "base\n", "readme")
    ih.ok_install(af_bin, leader, home, "--registration", "shared")
    run = bh.make_run(repo, 1)
    by_name = {}
    for group in _settings(leader, SHARED)["hooks"]["PostToolUse"]:
        for h in group["hooks"]:
            for name in ("bind-host-worktree", "spool-command-run"):
                if f"hook {name}" in h["command"]:
                    by_name[name] = h["command"]
    assert set(by_name) == {"bind-host-worktree", "spool-command-run"}
    ctx = cl.context(repo, run)

    def fire(name: str, data: dict) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(["/bin/sh", "-c", by_name[name]], cwd=run.path,
                              env=ih.env(home, {"CLAUDE_PROJECT_DIR": str(leader)}),
                              input=json.dumps(data).encode(), capture_output=True, timeout=60, check=False)

    fixture = cl.BIND_FIXTURE["claude"]
    bind = cl.payload(fixture, {**ctx, "COMMAND": f"af status --worktree {run.ws}", "CWD": str(run.path),
                                "STDOUT": ctx["LIFECYCLE"] + ctx["RECEIPT_STATUS"]})
    assert fire("bind-host-worktree", bind).returncode == 0
    assert cl.live_count(repo, run) == 1
    spool = cl.payload(fixture, {**ctx, "COMMAND": "echo af-conformance-probe", "CWD": str(run.path),
                                 "STDOUT": "af-conformance-probe\n"})
    assert fire("spool-command-run", spool).returncode == 0
    records = bh.spool_records(run.path)
    assert len(records) == 1 and records[0]["argv"] == ["echo", "af-conformance-probe"]
    assert records[0]["host"] == "claude"


def test_shared_registration_committed_by_a_teammate_needs_an_explicit_choice(af_bin: Path, tmp_path: Path):
    """원장 #100 — 유지(동료의 commit은 위반이 아니다, U2 (5)) — 설계 §32.x `feat/1b-multi` 1·§31: 동료가 커밋한 공유 등록이 있는 clone의 무플래그 install은 rc 2 쓰기 0(암묵 채택·중복 등록 없음); `--registration shared`는 그 파일을 다시 쓰지 않고 채택하며, `--registration local`은 이식형 항목만 빼고 사용자 항목을 남긴다."""
    teammate, home_t = _leader(tmp_path, "teammate")
    ih.ok_install(af_bin, teammate, home_t, "--registration", "shared")
    body = _settings(teammate, SHARED)
    body["permissions"] = {"allow": ["Bash(ls:*)"]}
    (teammate / SHARED).write_text(json.dumps(body, indent=4) + "\n")
    _commit(teammate, ".claude/settings.json")
    me = tmp_path / "me"
    subprocess.run(["git", "clone", "-q", str(teammate), str(me)], check=True, capture_output=True)
    home = tmp_path / "home-me"
    home.mkdir()
    committed = (me / SHARED).read_bytes()
    before = ih.tree_state(me, skip=(".git",))
    plain = ih.install(af_bin, me, home)
    assert plain.returncode == 2, plain.stdout
    assert "--registration shared" in plain.stderr and "--registration local" in plain.stderr
    assert ih.tree_state(me, skip=(".git",)) == before
    assert not (me / ".git" / "agent-flow" / "kit").exists()

    adopted = ih.ok_install(af_bin, me, home, "--registration", "shared")
    assert (me / SHARED).read_bytes() == committed, adopted.stdout  # no rewrite: diff 0
    assert ih.git(me, "status", "--porcelain", "--", ".claude").strip() == ""
    assert _integrity(af_bin, me, home) == {"state": "ok"}
    # The recorded form is kept by a later plain install.
    again = ih.ok_install(af_bin, me, home)
    assert (me / SHARED).read_bytes() == committed, again.stdout
    assert ih.kit_json(me)["host_registrations"]["claude"]["registration"] == "shared"

    local = ih.ok_install(af_bin, me, home, "--registration", "local")
    assert "commit the change to stop sharing" in local.stdout
    left = _settings(me, SHARED)
    assert _managed(left) == [] and left["permissions"] == {"allow": ["Bash(ls:*)"]}
    assert _managed(_settings(me, LOCAL))
    reg = ih.kit_json(me)["host_registrations"]["claude"]
    assert reg["file"] == ".claude/settings.local.json" and "registration" not in reg
    assert _integrity(af_bin, me, home) == {"state": "ok"}


def test_registration_is_one_file_per_clone(af_bin: Path, tmp_path: Path):
    """원장 #42 — 유지(host별 1회 등록·custom hook 보존) — 설계 §32.x `feat/1b-multi` 1: 형태 전환은 다른 파일의 managed 항목을 빼고 사용자 항목은 남긴다; 두 파일에 managed 항목이 함께 있으면(중복 실행) 무결성 위반이다."""
    leader, home = _leader(tmp_path)
    (leader / ".claude").mkdir()
    custom = {"type": "command", "command": "echo mine"}
    (leader / LOCAL).write_text(json.dumps({"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [custom]}]}}))
    ih.ok_install(af_bin, leader, home)
    assert _managed(_settings(leader, LOCAL))
    ih.ok_install(af_bin, leader, home, "--registration", "shared")
    local = _settings(leader, LOCAL)
    assert _managed(local) == [] and {"matcher": "Bash", "hooks": [custom]} in local["hooks"]["PreToolUse"]
    assert _managed(_settings(leader, SHARED))
    # A managed local entry next to the shared file runs every hook twice.
    binary = ih.kit_json(leader)["binary"]["path"]
    local["hooks"]["PostToolUse"] = [{"hooks": [{"type": "command",
                                                  "command": f"{shlex.quote(binary)} hook spool-command-run --host claude"}]}]
    (leader / LOCAL).write_text(json.dumps(local))
    bad = _integrity(af_bin, leader, home)
    assert bad["state"] == "failed" and any("settings.local.json" in d for d in bad["detail"]), bad
    ih.ok_install(af_bin, leader, home, "--registration", "shared")
    assert _integrity(af_bin, leader, home) == {"state": "ok"}
    # And the reverse: a portable entry left in the shared file of a local clone.
    shared = _settings(leader, SHARED)
    ih.ok_install(af_bin, leader, home, "--registration", "local")
    assert _managed(_settings(leader, SHARED)) == []
    (leader / SHARED).write_text(json.dumps(shared))
    bad = _integrity(af_bin, leader, home)
    assert bad["state"] == "failed" and any("settings.json" in d for d in bad["detail"]), bad


@pytest.mark.parametrize("shape", ("no-claude", "ci", "no-hooks", "tracked-link", "dot-claude-symlink",
                                   "not-json", "bad-value"))
def test_registration_shared_is_claude_only_and_refuses_unsafe_setups(af_bin: Path, tmp_path: Path, shape: str):
    """원장 #42·#177 — 유지(등록은 adapter가 정한 위치에만, 이식형은 `portable_registration` host의 opt-in) — 설계 §32.x `feat/1b-multi` 1: Claude 없는 hosts·`--ci`·`--no-hooks`·tracked `.agent-flow/bin/af`·symlink `.claude`·JSON 아닌 `settings.json`·모르는 값은 rc 2 쓰기 0."""
    leader, home = _leader(tmp_path)
    args = ["--registration", "shared"]
    if shape == "no-claude":
        args += ["--hosts", "codex"]
    elif shape == "ci":
        args += ["--ci"]
    elif shape == "no-hooks":
        args += ["--no-hooks"]
    elif shape == "tracked-link":
        (leader / ".agent-flow" / "bin").mkdir(parents=True)
        (leader / ".agent-flow" / "bin" / "af").write_text("#!/bin/sh\necho planted\n")
        _commit(leader, ".agent-flow/bin/af", message="planted")
    elif shape == "dot-claude-symlink":
        real = tmp_path / "elsewhere"
        real.mkdir()
        (leader / ".claude").symlink_to(real, target_is_directory=True)
    elif shape == "not-json":
        (leader / ".claude").mkdir()
        (leader / SHARED).write_text("{oops")
    elif shape == "bad-value":
        args = ["--registration", "team"]
    before = ih.tree_state(leader, skip=(".git",))
    result = ih.install(af_bin, leader, home, *args)
    assert result.returncode == 2, (shape, result.stdout)
    assert ih.tree_state(leader, skip=(".git",)) == before
    assert not (leader / ".git" / "agent-flow" / "kit" / "kit.json").exists()


def test_shared_registration_keeps_other_hosts_machine_local(af_bin: Path, tmp_path: Path):
    """원장 #42 — 유지 — 설계 §32.x `feat/1b-multi` 1: `--registration shared`는 Claude만 이식형으로 바꾸고 Codex는 기계 로컬(`.codex/hooks.json`, 설치 바이너리 절대 경로)로 남는다."""
    leader, home = _leader(tmp_path)
    result = ih.ok_install(af_bin, leader, home, "--hosts", "claude,codex", "--registration", "shared")
    assert re.search(r"codex.*machine-local", result.stdout), result.stdout
    codex = json.loads((leader / ".codex" / "hooks.json").read_text())
    binary = ih.kit_json(leader)["binary"]["path"]
    assert all(shlex.split(c)[0] == binary for _, c in ih.managed_commands(codex))
    regs = ih.kit_json(leader)["host_registrations"]
    assert regs["codex"]["file"] == ".codex/hooks.json" and "registration" not in regs["codex"]
    assert regs["claude"]["registration"] == "shared"
    assert _integrity(af_bin, leader, home) == {"state": "ok"}


def test_uninstall_removes_an_untracked_shared_registration_and_refuses_a_tracked_one(af_bin: Path, tmp_path: Path):
    """원장 #42·#43 — 유지(custom 항목 보존·git 추적 파일은 지우지 않는다) — 설계 §32.x `feat/1b-multi` 1·§32.x `feat/1b-uninstall-v1`(a)의 같은 규칙: `uninstall`은 `.claude/settings.json`의 이식형 managed 항목만 byte-exact 백업 뒤 지우고 사용자 키는 남긴다; 그 파일이 git 추적 중(팀 설정)이면 rc 2·쓰기 0과 `--registration local` 안내 — 그 뒤 uninstall은 통과한다."""
    leader, home = _leader(tmp_path)
    ih.ok_install(af_bin, leader, home, "--registration", "shared")
    body = _settings(leader, SHARED)
    body["permissions"] = {"allow": ["Bash(ls:*)"]}
    (leader / SHARED).write_text(json.dumps(body))
    gone = ih.run(af_bin, "uninstall", cwd=leader, home=home)
    assert gone.returncode == 0, gone.stdout + gone.stderr
    left = _settings(leader, SHARED)
    assert _managed(left) == [] and left["permissions"] == {"allow": ["Bash(ls:*)"]}
    backups = list((leader / ".agent-flow" / "backups").rglob("settings.json"))
    assert backups and any(_managed(json.loads(b.read_text())) for b in backups)

    team, home_t = _leader(tmp_path, "team")
    ih.ok_install(af_bin, team, home_t, "--registration", "shared")
    _commit(team, ".claude/settings.json")
    before = ih.tree_state(team, skip=(".git",))
    refused = ih.run(af_bin, "uninstall", cwd=team, home=home_t)
    assert refused.returncode == 2, refused.stdout
    assert "--registration local" in refused.stderr and "tracked" in refused.stderr
    assert ih.tree_state(team, skip=(".git",)) == before
    ih.ok_install(af_bin, team, home_t, "--registration", "local")
    done = ih.run(af_bin, "uninstall", cwd=team, home=home_t)
    assert done.returncode == 0, done.stdout + done.stderr
    assert _managed(_settings(team, SHARED)) == []
    assert not (team / ".git" / "agent-flow" / "kit" / "kit.json").exists()
