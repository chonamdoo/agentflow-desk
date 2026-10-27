"""Managed hook registration guards (design §6 `hook <name>`·§13, packaging r1 §4.2·§4.5, multi r1 U2).

Stage 1a registers the five hooks for the Claude host in the machine-local,
untracked ``.claude/settings.local.json``. The hook bodies arrive with
``feat/1-boundary-hooks``; here the guards fix where and how they are
registered and that a replaced installed binary is detected.
"""

from __future__ import annotations

import json
import shlex
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih

EVENTS = {
    "guard-host-worktree": ("PreToolUse",),
    "guard-protected-branch": ("PreToolUse",),
    "bind-host-worktree": ("PostToolUse", "PostToolUseFailure"),
    "worktree-tripwire": ("PostToolUse", "PostToolUseFailure"),
    "spool-command-run": ("PostToolUse", "PostToolUseFailure"),
}


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "my leader's repo")


def _registered(leader: Path) -> dict[str, list[str]]:
    """hook name -> events it is registered under (managed entries only)."""
    binary = ih.kit_json(leader)["binary"]["path"]
    out: dict[str, list[str]] = {}
    for event, command in ih.managed_commands(ih.claude_settings(leader)):
        argv = shlex.split(command)
        if argv and argv[0] == binary:
            out.setdefault(argv[2], []).append(event)
    return {name: sorted(events) for name, events in out.items()}


def test_managed_hooks_route_through_portable_launcher(af_bin: Path, leader: Path, home: Path):
    """원장 #177 — 유지(hook은 설치 바이너리 절대 경로(shell-quoted) `af hook <name>`으로만 실행 — 인터프리터·sh 간접·PATH 의존 없음)."""
    ih.ok_install(af_bin, leader, home)
    binary = ih.kit_json(leader)["binary"]["path"]
    assert " " in binary and "'" in binary
    commands = ih.managed_commands(ih.claude_settings(leader))
    assert commands
    for _, command in commands:
        argv = shlex.split(command)
        assert argv[0] == binary
        assert argv[1] == "hook" and argv[2] in EVENTS
        assert argv[3:] in ([], ["--host", "claude"])
        assert command.startswith(shlex.quote(binary) + " ")
        assert not any(word in command for word in ("python", "node ", "/bin/sh", "bash", "env "))
    for event, command in commands:
        result = subprocess.run(command, shell=True, cwd="/", env={"LC_ALL": "C"}, input="{}",
                                capture_output=True, text=True, timeout=30)
        assert result.returncode == 0, (event, command, result.stderr)
    assert ih.kit_json(leader)["managed_hooks"] == {
        name: {"events": list(events), "hosts": ["claude"]} for name, events in sorted(EVENTS.items())
    }


def test_managed_hooks_register_once_cwd_independent_and_keep_custom_hooks(af_bin: Path, leader: Path,
                                                                           home: Path, tmp_path: Path):
    """원장 #42 — 유지(managed hook은 cwd 독립 명령으로 host별 1회 등록되고 사용자 custom hook·다른 설정은 보존된다)."""
    settings = leader / ".claude" / "settings.local.json"
    settings.parent.mkdir()
    custom = {"type": "command", "command": "echo custom"}
    settings.write_text(json.dumps({
        "permissions": {"allow": ["Bash(ls:*)"]},
        "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [custom]}],
                  "Stop": [{"hooks": [{"type": "command", "command": "echo stop"}]}]},
    }))
    for _ in range(3):
        ih.ok_install(af_bin, leader, home)
    assert _registered(leader) == {name: sorted(events) for name, events in EVENTS.items()}
    body = ih.claude_settings(leader)
    assert body["permissions"] == {"allow": ["Bash(ls:*)"]}
    assert {"matcher": "Bash", "hooks": [custom]} in body["hooks"]["PreToolUse"]
    assert body["hooks"]["Stop"] == [{"hooks": [{"type": "command", "command": "echo stop"}]}]
    elsewhere = tmp_path / "elsewhere"
    elsewhere.mkdir()
    binary = ih.kit_json(leader)["binary"]["path"]
    for _, command in ih.managed_commands(body):
        if shlex.split(command)[0] != binary:
            continue
        result = subprocess.run(command, shell=True, cwd=elsewhere, env=ih.env(home), input="{}",
                                capture_output=True, text=True, timeout=30)
        assert result.returncode == 0, (command, result.stderr)
    digest = ih.kit_json(leader)["host_registrations"]["claude"]["digest"]
    body["hooks"]["Stop"].append({"hooks": [{"type": "command", "command": "echo more"}]})
    settings.write_text(json.dumps(body))
    ih.ok_install(af_bin, leader, home)
    assert ih.kit_json(leader)["host_registrations"]["claude"]["digest"] == digest


@pytest.mark.parametrize("shape", ("symlink", "fifo", "not-json", "dot-claude-symlink", "tracked"))
def test_claude_registration_is_machine_local_and_untracked(af_bin: Path, leader: Path, home: Path,
                                                            tmp_path: Path, shape: str):
    """원장 해당 없음 — multi r1 U2·packaging r1 §5.1 (6): 등록 파일은 기계 로컬·untracked 일반 파일만 — symlink·FIFO·손상·tracked·`.claude` symlink는 rc 2, 쓰기 0."""
    import os

    claude = leader / ".claude"
    settings = claude / "settings.local.json"
    if shape == "dot-claude-symlink":
        real = tmp_path / "shared-claude"
        real.mkdir()
        claude.symlink_to(real, target_is_directory=True)
    else:
        claude.mkdir()
    if shape == "symlink":
        (tmp_path / "s.json").write_text("{}")
        settings.symlink_to(tmp_path / "s.json")
    elif shape == "fifo":
        os.mkfifo(settings)
    elif shape == "not-json":
        settings.write_text("{oops")
    elif shape == "tracked":
        settings.write_text("{}")
        ih.git(leader, "add", "-f", ".claude/settings.local.json")
        ih.git(leader, "-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "s")
    before = ih.tree_state(leader, skip=(".git",))
    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2, result.stdout
    assert ".claude" in result.stderr
    assert ih.tree_state(leader, skip=(".git",)) == before
    assert not (leader / ".git" / "agent-flow" / "kit").exists()


def test_installed_registrations_have_no_user_prompt_submit_hook(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — midrun r1 §12(#162 1a 대응): 설치 등록에 `UserPromptSubmit` hook이 없다(발화 provenance hook은 1b 조건부)."""
    ih.ok_install(af_bin, leader, home)
    body = ih.claude_settings(leader)
    assert "UserPromptSubmit" not in body.get("hooks", {})
    assert not (leader / ".claude" / "settings.json").exists()
    assert all(events != ["UserPromptSubmit"] for events in _registered(leader).values())


def test_replaced_launcher_content_is_detected(af_bin: Path, leader: Path, home: Path, tmp_path: Path):
    """원장 #368 — 유지(설치 launcher(바이너리) 내용 교체는 기록 digest 대조로 탐지된다 — relay는 그 inode를 실행하지 않고, 복구는 백업 뒤 신뢰 바이트로)."""
    ih.ok_install(af_bin, leader, home)
    binary = ih.installed_binary(leader)
    planted = tmp_path / "planted"
    script = f"#!/bin/sh\necho planted >> '{planted}'\n"
    binary.write_text(script)
    binary.chmod(0o755)
    for args in (("kit", "assets", "--list"), ("replay", "--run", "0192f3a4-5b6c-7000-8000-000000000001")):
        result = ih.run(af_bin, *args, cwd=leader, home=home)
        assert result.returncode == 2, args
        assert "installation could not be verified" in result.stderr
    status = ih.run(af_bin, "status", cwd=leader, home=home)
    assert status.returncode == 0
    assert json.loads(status.stdout)["install"]["binary"] == "mismatch"
    assert not planted.exists()

    result = ih.install(af_bin, leader, home)
    assert result.returncode == 2 and "--replace-managed-binary" in result.stderr
    result = ih.ok_install(af_bin, leader, home, "--replace-managed-binary")
    assert binary.read_bytes() == af_bin.read_bytes()
    backups = [p for p in (leader / ".agent-flow" / "backups").rglob("*") if p.is_file()]
    assert [p.read_text() for p in backups] == [script]
    assert not planted.exists()
    assert json.loads(ih.run(af_bin, "status", cwd=leader, home=home).stdout)["install"]["binary"] == "verified"
