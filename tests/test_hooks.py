"""Managed hook guards: registration (design §6 `hook <name>`·§13, packaging r1 §4.2·§4.5, multi r1 U2)
and host event normalization (design §2 Host → Control, §8.2, §9; R12 r1 §3.3 rules 1–8).

Stage 1a registers the five hooks for the Claude host in the machine-local,
untracked ``.claude/settings.local.json``; these guards fix where and how
they are registered and that a replaced installed binary is detected.

``HostEvent`` is the only way a host payload reaches the core. The
normalization guards drive ``af host normalize --host <h>`` (stdin = the raw
hook payload) and read the normalized event; the hook binaries call the same
adapter function.
"""

from __future__ import annotations

import copy
import hashlib
import itertools
import json
import shlex
import subprocess
from pathlib import Path

import pytest

import host_cli as hc
import install_helpers as ih

EVENTS = {
    "guard-host-worktree": ("PreToolUse",),
    "guard-protected-branch": ("PreToolUse",),
    "bind-host-worktree": ("PostToolUse", "PostToolUseFailure"),
    "worktree-tripwire": ("PostToolUse", "PostToolUseFailure"),
    "spool-command-run": ("PostToolUse", "PostToolUseFailure"),
    "session-render": ("SessionStart",),  # 1b, matcher compact|resume (§33.10)
    "session-compacting": ("PreCompact",),  # 1b, observation only (§33.11)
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


# --- host event normalization ------------------------------------------------

ADAPTERS_1A = ("claude", "generic")


def _scenarios() -> dict:
    return hc.fixture("payloads.json")["scenarios"]


def _event_class(event: str) -> str:
    return "post_tool_or_failure" if event in ("post_tool", "post_tool_failure") else event


# --- rule 7: partial-record equivalence -------------------------------------------


@pytest.mark.parametrize("scenario", sorted(_scenarios()))
def test_host_payload_fixtures_normalize_to_the_same_partial_fact(af_bin: Path, tmp_path: Path, scenario: str):
    """원장 #195 — 유지(host마다 다른 payload가 같은 부분 레코드로 정규화된다; R12 K4 규칙 7).

    For one scenario every 1a adapter yields the same ``(event_class,
    tool.class, command, paths)``; exit code, event name, success report and
    session fields are host columns with per-host expected values.
    """
    case = _scenarios()[scenario]
    partials = set()
    for host in ADAPTERS_1A:
        event = hc.normalize(af_bin, tmp_path, host, case[host])
        assert set(event) == hc.HOST_EVENT_KEYS
        assert event["host"] == host
        partial = {
            "event_class": _event_class(event["event"]),
            "tool_class": event["tool"]["class"],
            "command": event["command"],
            "paths": event["paths"],
        }
        assert partial == case["partial"], host
        partials.add(json.dumps(partial, sort_keys=True))
        columns = {key: event[key] for key in case["columns"][host]}
        assert columns == case["columns"][host], host
    assert len(partials) == 1


# --- rule 1: exit code ------------------------------------------------------------


@pytest.mark.parametrize(
    ("extra", "expected"),
    (
        ({}, (None, "none")),
        ({"exit_code": None}, (None, "none")),
        ({"exit_code": True}, (None, "none")),
        ({"exit_code": False}, (None, "none")),
        ({"exit_code": "0"}, (None, "none")),
        ({"exit_code": 0.0}, (None, "none")),
        ({"exit_code": [0]}, (None, "none")),
        ({"exit_code": 0}, (0, "payload")),
        ({"exit_code": 1}, (1, "payload")),
        ({"exitCode": 2}, (2, "payload")),
        ({"returncode": 3}, (3, "payload")),
        ({"tool_response": {"return_code": 4}}, (4, "payload")),
        ({"exit_code": 255}, (255, "payload")),
        ({"exit_code": 256}, (None, "none")),
        ({"exit_code": -1}, (None, "none")),
        ({"exit_code": 4294967296}, (None, "none")),
    ),
    ids=(
        "absent", "null", "true", "false", "string", "float", "list",
        "zero", "one", "exitCode", "returncode", "nested-return_code",
        "255", "256", "negative", "2^32",
    ),
)
def test_spool_missing_exit_code_is_null_not_zero(af_bin: Path, tmp_path: Path, extra: dict, expected):
    """원장 #196 — 유지(exit code가 없으면 0이 아니라 null; bool·문자열·실수는 exit code가 아니다).

    The spool hook (PR 5) writes ``HostEvent.exit_code`` as is, so the
    normalized value is the spool value.
    """
    payload = {"event": "post_tool", "tool_name": "bash", "tool_input": {"command": "pytest -q"}}
    payload.update(extra)
    event = hc.normalize(af_bin, tmp_path, "generic", payload)
    assert (event["exit_code"], event["exit_source"]) == expected
    assert event["host_reported_success"] is None


@pytest.mark.parametrize("host", ADAPTERS_1A)
def test_hook_exit_code_absent_is_null(af_bin: Path, tmp_path: Path, host: str):
    """원장 #196 — 유지(exit code 키가 없는 payload는 어느 adapter에서도 `exit_code: null`)."""
    for case in _scenarios().values():
        payload = case[host]
        if any(key in json.dumps(payload) for key in ('"exit_code"', '"exitCode"', '"returncode"', '"return_code"')):
            continue
        if payload.get("hook_event_name") == "PostToolUseFailure":
            continue
        event = hc.normalize(af_bin, tmp_path, host, payload)
        assert event["exit_code"] is None
        assert event["exit_source"] == "none"


def test_claude_adapter_maps_post_tool_use_failure(af_bin: Path, tmp_path: Path):
    """원장 #326 — 변경(gate는 제어기 verify만; `PostToolUseFailure`의 `Exit code N`은 파싱된 N이지만 라우팅 전용이며 success 보고는 exit 0으로 승격되지 않는다, R12 K5).

    ``PostToolUseFailure.error`` first line ``Exit code N`` is ``exit_code: N,
    exit_source: failure_error, host_reported_success: false``; a failure
    without that line (the shell never started, an interrupt) stays ``null``.
    """
    base = {
        "session_id": "s1",
        "cwd": "/work/repo",
        "hook_event_name": "PostToolUseFailure",
        "tool_name": "Bash",
        "tool_input": {"command": "pytest -q"},
        "tool_use_id": "toolu_9",
    }
    cases = (
        ("Exit code 7\nFAILED t", 7, "failure_error"),
        ("Exit code 0", 0, "failure_error"),
        ("Exit code 127\nbash: nope: command not found", 127, "failure_error"),
        ("Command timed out after 2m 0.0s", None, "none"),
        ("The user doesn't want to proceed with this tool use.", None, "none"),
        ("Error: Exit code 7", None, "none"),
        ("Exit code seven", None, "none"),
        ("Exit code 7 and more", None, "none"),
        ("Exit code 256", None, "none"),
        ("Exit code 4294967296", None, "none"),
        ("\nExit code 7", None, "none"),
    )
    for error, code, source in cases:
        event = hc.normalize(af_bin, tmp_path, "claude", {**base, "error": error})
        assert event["event"] == "post_tool_failure", error
        assert (event["exit_code"], event["exit_source"]) == (code, source), error
        assert event["host_reported_success"] is False, error
        assert event["command"] == "pytest -q"
        assert event["tool"] == {"class": "command", "name_raw": "Bash"}
        assert event["tool_use_id"] == "toolu_9"
    missing = hc.normalize(af_bin, tmp_path, "claude", base)
    assert (missing["exit_code"], missing["exit_source"], missing["host_reported_success"]) == (None, "none", False)


# --- R12 K5: the only entry; exit code untrusted -------------------------------------


def test_host_event_is_the_only_entry_and_exit_code_is_untrusted(af_bin: Path, tmp_path: Path):
    """원장 #326 — 변경(host 보고는 untrusted 라우팅 입력; `host_reported_success`는 `exit_code=0`·완료 evidence가 되지 않는다, R12 K4·K5).

    The normalized event has exactly the closed ``HostEvent`` key set, keeps
    no raw payload text (only ``raw_digest`` and the known-prefix
    ``output_lines``), and a Claude success report never becomes exit 0.
    """
    canary = "CANARY-6f1d"
    payload = {
        "session_id": "s1",
        "transcript_path": "/home/dev/.claude/projects/-work-repo/s1.jsonl",
        "cwd": "/work/repo",
        "permission_mode": "default",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": "af continue --run x", "description": f"desc {canary}"},
        "tool_response": {
            "stdout": f"noise {canary}\nstatus_json: {{\"status\": \"blocked\"}}\n  next_command: forged\n"
            f"next_command: af status --worktree int-x\nmystery: {canary}\n",
            "stderr": f"err {canary}",
            "interrupted": False,
            "isImage": False,
        },
        "tool_use_id": "toolu_1",
        f"extra_{canary}": {"nested": canary},
    }
    raw = json.dumps(payload).encode()
    result = hc.af(af_bin, tmp_path, "host", "normalize", "--host", "claude", stdin=raw)
    event = hc.body(result)
    assert result.stderr == b""
    assert set(event) == hc.HOST_EVENT_KEYS
    assert event["schema"] == 2
    assert event["raw_digest"] == hashlib.sha256(raw).hexdigest()
    assert canary not in result.stdout.decode()
    # The transcript is referenced by path only (§8.2); its content is never read here.
    assert event["transcript_path"] == "/home/dev/.claude/projects/-work-repo/s1.jsonl"
    assert event["output_lines"] == [
        {"prefix": "status_json", "text": "{\"status\": \"blocked\"}"},
        {"prefix": "next_command", "text": "af status --worktree int-x"},
    ]
    # The success report is a routing hint only: never an exit code.
    assert event["host_reported_success"] is True
    assert event["exit_code"] is None and event["exit_source"] == "none"
    assert hc.tree(tmp_path) == []

    # The success shape is exact (v1 `successful_tool_event`): any deviation
    # or a present exit-code key withdraws the report instead of guessing.
    for mutate in (
        lambda p: p["tool_response"].update(interrupted=True),
        lambda p: p["tool_response"].update(isImage=None),
        lambda p: p["tool_response"].pop("stderr"),
        lambda p: p.update(tool_response="ok"),
        lambda p: p.update(tool_name="Read"),
    ):
        changed = json.loads(raw)
        mutate(changed)
        event = hc.normalize(af_bin, tmp_path, "claude", changed)
        assert event["host_reported_success"] is None
        assert event["exit_code"] is None
    with_key = json.loads(raw)
    with_key["tool_response"]["exit_code"] = 0
    event = hc.normalize(af_bin, tmp_path, "claude", with_key)
    assert (event["exit_code"], event["exit_source"], event["host_reported_success"]) == (0, "payload", None)


@pytest.mark.parametrize("host", ADAPTERS_1A)
@pytest.mark.parametrize(
    "raw",
    (b"", b"not json", b"[]", b"null", b"3", b'{"tool_name": 3}', b'{"tool_input": "x"}', b"\xff\xfe{"),
    ids=("empty", "text", "list", "null", "number", "tool-int", "input-str", "bad-utf8"),
)
def test_garbage_payloads_normalize_without_failing(af_bin: Path, tmp_path: Path, host: str, raw: bytes):
    """원장 해당 없음 — 설계 §8.2·R12 §3.3 규칙 5의 전제(hook 입력이 무엇이든 정규화는 실패하지 않는다; #203 hook 경로는 PR 5).

    Undecodable or non-object input still yields a closed ``HostEvent``
    (``event: unknown``, structure-only ``unrecognized_payload``) and rc 0.
    """
    result = hc.af(af_bin, tmp_path, "host", "normalize", "--host", host, stdin=raw)
    event = hc.body(result)
    assert set(event) == hc.HOST_EVENT_KEYS
    assert event["event"] == "unknown"
    assert event["exit_code"] is None and event["command"] is None
    assert event["unrecognized_payload"] is not None
    assert event["raw_digest"] == hashlib.sha256(raw).hexdigest()


# --- rule 2: command key priority ------------------------------------------------------


LIFECYCLE = "af continue --worktree int-0001"
DESTRUCTIVE = "rm -rf /work/repo/must-not-be-executed"
PRIORITY_CASES = (
    *(({key: LIFECYCLE}, LIFECYCLE) for key in ("command", "cmd", "script", "shell_command")),
    ({"shell_command": LIFECYCLE, "script": LIFECYCLE, "cmd": LIFECYCLE, "command": DESTRUCTIVE}, DESTRUCTIVE),
    ({"shell_command": DESTRUCTIVE, "script": DESTRUCTIVE, "cmd": DESTRUCTIVE, "command": LIFECYCLE}, LIFECYCLE),
    ({"shell_command": LIFECYCLE, "script": LIFECYCLE, "cmd": DESTRUCTIVE, "command": ""}, DESTRUCTIVE),
    ({"shell_command": LIFECYCLE, "script": DESTRUCTIVE, "cmd": "", "command": ""}, DESTRUCTIVE),
    ({"shell_command": LIFECYCLE, "script": None, "cmd": 7, "command": ["rm"]}, LIFECYCLE),
)


@pytest.mark.parametrize("host", ADAPTERS_1A)
def test_command_key_priority_is_independent_of_hash_seed(af_bin: Path, tmp_path: Path, host: str):
    """원장 #319 — 유지(명령 키가 여럿이면 선언 우선순위 `command > cmd > script > shell_command`로 같은 명령, 입력 키 순서 무관).

    The v1 hazard was hash-seed-dependent iteration. The Rust binary has no
    hash seed, so the meaningful counterpart is the *input* order: every
    permutation of each case's keys yields the same command.
    """
    tool = "Bash" if host == "claude" else "bash"
    event_key = {"hook_event_name": "PreToolUse"} if host == "claude" else {"event": "pre_tool"}
    for tool_input, expected in PRIORITY_CASES:
        seen = set()
        for order in itertools.permutations(tool_input.items()):
            payload = {**event_key, "tool_name": tool, "tool_input": dict(order)}
            seen.add(hc.normalize(af_bin, tmp_path, host, payload)["command"])
        assert seen == {expected}, tool_input


# --- rule 3: tool name alternation ------------------------------------------------------


@pytest.mark.parametrize(
    ("host", "tool"),
    (
        ("claude", "Bash"),
        ("generic", "bash"),
        ("generic", "shell"),
        ("generic", "run_terminal_cmd"),
        ("generic", "local_shell"),
        ("generic", "execute_command"),
        ("generic", "terminal"),
    ),
)
def test_hook_accepts_host_specific_command_tool_names(af_bin: Path, tmp_path: Path, host: str, tool: str):
    """원장 #195 — 유지(command tool 목록은 host 셸 tool 이름 전부, 정확 일치 alternation만; 모르는 이름은 차단 없는 `unrecognized_payload`).

    Every declared command tool name of the adapter classifies as
    ``command``; near misses never do; the declared matcher is the exact
    alternation of the declared names.
    """
    event_key = {"hook_event_name": "PostToolUse"} if host == "claude" else {"event": "post_tool"}
    payload = {**event_key, "tool_name": tool, "tool_input": {"command": "go test ./..."}}
    event = hc.normalize(af_bin, tmp_path, host, payload)
    assert event["tool"] == {"class": "command", "name_raw": tool}
    assert event["command"] == "go test ./..."
    assert event["unrecognized_payload"] is None

    caps = hc.capabilities(af_bin, tmp_path, host)
    names = caps["command_tools"]
    assert tool in names
    assert caps["command_matcher"] == "|".join(names)
    assert all(name.replace("_", "").isalnum() for name in names)

    for near in (f"{tool}2", f"my_{tool}", f"{tool} ", f"{tool}ful", f"x{tool}", f"{tool}_exec"):
        miss = hc.normalize(af_bin, tmp_path, host, {**payload, "tool_name": near})
        assert miss["tool"] == {"class": "other", "name_raw": near}, near
        assert miss["command"] is None, near
        assert miss["unrecognized_payload"] is not None, near


def test_unrecognized_payload_keeps_structure_only(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §12 `unrecognized_payload`(구조 allowlist 키 이름·타입·크기만, 원문 0)."""
    secret = "sk-ant-api03-CANARYCANARY"
    payload = {
        "hook_event_name": "PostToolUse",
        "tool_name": "MysteryTool",
        "tool_input": {"query": secret},
        f"key_{secret}": secret,
    }
    result = hc.af(af_bin, tmp_path, "host", "normalize", "--host", "claude", stdin=json.dumps(payload).encode())
    event = hc.body(result)
    assert secret not in result.stdout.decode()
    report = event["unrecognized_payload"]
    assert report["reason"] == "unknown_tool"
    names = [key["name"] for key in report["keys"]]
    assert "tool_name" in names and "tool_input" in names and "hook_event_name" in names
    assert all(set(key) == {"name", "type", "size"} for key in report["keys"])
    assert None in names  # the non-allowlisted key is counted but not named


# --- input hygiene: lone surrogates, size limit (design §5 (vi)) -------------------------


@pytest.mark.parametrize("host", ADAPTERS_1A)
def test_lone_surrogate_escapes_are_replaced_not_fatal(af_bin: Path, tmp_path: Path, host: str):
    """원장 해당 없음 — 설계 §5 provider.error 관측 규칙 (vi)(짝 없는 surrogate escape는 U+FFFD로 치환하고 payload 전체를 버리지 않는다 — host(Node) JSON이 받아들이는 입력을 잃으면 PR 5 사전 차단이 fail-open이 된다).

    A command ending in ``\\udc00`` keeps its event, tool class and command
    (with U+FFFD); a valid surrogate pair and an escaped backslash are left
    as they are.
    """
    if host == "claude":
        head = '{"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": '
    else:
        head = '{"event": "pre_tool", "tool_name": "bash", "tool_input": {"command": '
    cases = (
        (r'"rm -rf /work/repo \udc00"', "rm -rf /work/repo \ufffd"),
        (r'"a \ud800 b"', "a \ufffd b"),
        (r'"a \ud800\u0041"', "a \ufffdA"),
        (r'"\udfff\ud83d\ude00\ud83d"', "\ufffd\U0001f600\ufffd"),
        (r'"keep \\udc00 literal"', "keep \\udc00 literal"),
    )
    for literal, expected in cases:
        raw = (head + literal + "}}").encode()
        event = hc.normalize(af_bin, tmp_path, host, raw)
        assert event["event"] == "pre_tool", literal
        assert event["tool"]["class"] == "command", literal
        assert event["command"] == expected, literal
        assert event["unrecognized_payload"] is None, literal
        assert event["raw_digest"] == hashlib.sha256(raw).hexdigest()


def test_oversized_payload_is_too_large_not_a_crash(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.2(입력 크기 상한: 초과 payload는 `unrecognized_payload{reason: too_large}`, rc 0, 패닉 없음; digest는 전체 입력)."""
    limit = hc.capabilities(af_bin, tmp_path, "claude")["limits"]["payload_bytes"]
    head = b'{"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "'
    raw = head + b"x" * (limit + 1 - len(head) - 4) + b'"}}\n'
    assert len(raw) == limit + 1
    event = hc.normalize(af_bin, tmp_path, "claude", raw)
    assert event["unrecognized_payload"] == {"reason": "too_large", "keys": []}
    assert event["event"] == "unknown" and event["command"] is None
    assert event["raw_digest"] == hashlib.sha256(raw).hexdigest()
    at_limit = head + b"x" * (limit - len(head) - 4) + b'"}}\n'
    assert len(at_limit) == limit
    assert hc.normalize(af_bin, tmp_path, "claude", at_limit)["tool"]["class"] == "command"


def test_output_lines_are_capped(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §2·R12 규칙 8(알려진 접두어 줄만, 개수 상한 — hook 출력이 무한히 커지지 않는다)."""
    cap = hc.capabilities(af_bin, tmp_path, "claude")["limits"]["output_lines"]
    stdout = "".join(f"status_json: {i}\n" for i in range(cap + 50))
    payload = {
        "hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "af status"},
        "tool_response": {"stdout": stdout, "stderr": "", "interrupted": False, "isImage": False},
    }
    lines = hc.normalize(af_bin, tmp_path, "claude", payload)["output_lines"]
    assert len(lines) == cap
    assert lines[0] == {"prefix": "status_json", "text": "0"}


# --- hook bodies: bind · tripwire · spool · protected branch (PR 5) -----------------

import concurrent.futures  # noqa: E402
import os  # noqa: E402

import boundary_helpers as bh  # noqa: E402
import ledger_fixture as lf  # noqa: E402


@pytest.fixture
def rp(af_bin: Path, tmp_path: Path) -> bh.Repo:
    return bh.setup_repo(af_bin, tmp_path)


def _cache_files(rp: bh.Repo) -> list[Path]:
    directory = rp.leader / ".agent-flow" / "cache"
    return sorted(directory.iterdir()) if directory.exists() else []


def _parallel(n: int, call):
    with concurrent.futures.ThreadPoolExecutor(max_workers=n) as pool:
        return list(pool.map(lambda _: call(), range(n)))


def test_parallel_tripwire_calls_yield_one_observation_and_one_token(rp: bh.Repo):
    """원장 #165 — 유지(같은 세션의 병렬 tripwire ×6: 불변·정상 pull은 모두 통과, status 축 편집은 모두 정지 안내; hook은 fact를 만들지 않는다 — `leader.observed` 1건·token 1개는 다음 `continue`가 만든다(PR 9), multi r1 T4·K-M6)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    ledger = bh.ledger_bytes(rp, a)
    for result in _parallel(6, lambda: bh.tripwire(rp, "pytest -q", a.path)):
        assert result.returncode == 0, result.stderr
    bh.fast_forward_leader(rp)
    for result in _parallel(6, lambda: bh.tripwire(rp, "pytest -q", a.path)):
        assert result.returncode == 0, result.stderr
    (rp.leader / "edited.txt").write_text("by the user\n")
    results = _parallel(6, lambda: bh.tripwire(rp, "pytest -q", a.path))
    assert [r.returncode for r in results] == [2] * 6
    assert all("edited.txt" in r.stderr and f"af continue --worktree {a.ws}" in r.stderr for r in results)
    assert bh.ledger_bytes(rp, a) == ledger
    files = _cache_files(rp)
    assert [p.name for p in files] == ["tripwire-stamps.json"]
    json.loads(files[0].read_text("utf-8"))


def test_hook_exit_zero_never_deadlocks(rp: bh.Repo):
    """원장 #203 — 유지(PreToolUse 판정기는 예외·판정 불가·손상 입력에서 exit 0으로 통과 — 도구 호출을 막는 데드락 0; 깊은 중첩·잘린 인용도 죽지 않는다)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    raw_inputs = [b"", b"not json", b"[]", b"{\"tool_input\": " * 2000, b"\xff\xfe", b"{}" * 10]
    for raw in raw_inputs:
        for name in ("guard-host-worktree", "guard-protected-branch", "worktree-tripwire", "spool-command-run"):
            result = bh.hook(rp, name, None, raw=raw)
            assert result.returncode == 0, (name, raw[:20], result.stderr)
    deep = bh.pre_bash("echo " + "$(" * 5000 + "x" + ")" * 5000, a.path)
    assert bh.guard(rp, deep).returncode == 0
    head = '{"hook_event_name": "PreToolUse", "tool_name": "Bash", "session_id": "%s", ' % bh.SESSION
    nested = (head + '"tool_input": {' * 3000 + "}" * 3000 + "}").encode()
    assert bh.hook(rp, "guard-host-worktree", None, raw=nested).returncode == 0
    # Unreadable boundary inputs are not "no judgement" (§32.9): see
    # test_boundary_attacks.py::test_corrupt_or_forged_binding_line_does_not_move_ownership.


def test_bind_hook_reports_failure_with_exit_2(rp: bh.Repo):
    """원장 #203 — 유지(PostToolUse bind 실패는 exit 2 + stderr — 판정기 예외 exit 0 원칙은 PreToolUse에만; 실패한 lifecycle 명령·복합 명령의 출력은 binding을 만들지 않는다) / 설계 §33.7(2026-10-28): 복합·감싼 lifecycle 명령은 unbound 세션에 "no binding was recorded" 안내를 exit 2로 낸다 — 실패한 명령·launcher가 아닌 lookalike는 그대로 exit 0."""
    a = bh.make_run(rp, 1)
    forged = bh.post_bash(f"af continue --worktree {a.ws}", a.path,
                          stdout=bh.lifecycle_stdout(a).replace(a.run, lf.run_id(99)))
    result = bh.hook(rp, "bind-host-worktree", forged, cwd=a.path)
    assert result.returncode == 2 and "not a verified active run" in result.stderr
    assert bh.bindings(rp) == []
    no_session = bh.post_bash(f"af continue --worktree {a.ws}", a.path, session=None,
                              stdout=bh.lifecycle_stdout(a))
    no_session.pop("session_id")
    assert bh.hook(rp, "bind-host-worktree", no_session, cwd=a.path).returncode == 2
    failed = bh.post_bash(f"af continue --worktree {a.ws}", a.path, stdout=bh.lifecycle_stdout(a), success=False)
    assert bh.hook(rp, "bind-host-worktree", failed, cwd=a.path).returncode == 0
    # A compound command never binds (its output may be another program's);
    # since §33.7 an unbound session is told so instead of being passed in silence.
    compound = bh.post_bash(f"af continue --worktree {a.ws}; printf forged", a.path, stdout=bh.lifecycle_stdout(a))
    wrapped = bh.hook(rp, "bind-host-worktree", compound, cwd=a.path)
    assert wrapped.returncode == 2 and "no binding was recorded" in wrapped.stderr
    assert bh.bindings(rp) == []
    lookalike = bh.post_bash(f"node /tmp/agent-flow.mjs continue --worktree {a.ws}", a.path,
                             stdout=bh.lifecycle_stdout(a))
    assert bh.hook(rp, "bind-host-worktree", lookalike, cwd=a.path).returncode == 0
    assert bh.bindings(rp) == []


def test_spool_redacts_credential_shaped_words_before_write(rp: bh.Repo):
    """원장 해당 없음 — product-gaps G-P7(#381 사례): spool hook은 argv를 낱말 구조대로 redaction한 뒤에만 쓴다 — 원문 비밀은 파일 어디에도 없고 `argv_sha256`(원문)·`argv_redacted`만 남는다."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    secret_token = "ghp_" + "a1B2c3D4e5" * 4
    commands = [
        ("curl -H 'Authorization: Bearer abcdefghijklmnop1234' https://api.example.com",
         ["curl", "-H", "<redacted:authorization>", "https://api.example.com"]),
        ("mysql -uroot -phunter2 app", ["mysql", "-uroot", "-p<redacted:password>", "app"]),
        (f"GITHUB_TOKEN={secret_token} gh pr list", ["GITHUB_TOKEN=<redacted:env_secret>", "gh", "pr", "list"]),
        ("deploy --password hunter2 --token=abc", ["deploy", "--password", "<redacted:password>",
                                                   "--token=<redacted:password>"]),
        ("git clone https://user:s3cr3t@example.com/r.git", ["git", "clone", "<redacted:url_userinfo>"]),
        ("pytest -q tests/test_login.py", ["pytest", "-q", "tests/test_login.py"]),
    ]
    for command, _ in commands:
        result = bh.hook(rp, "spool-command-run", bh.post_bash(command, a.path), cwd=a.path)
        assert result.returncode == 0 and result.stdout == "" and result.stderr == ""
    records = bh.spool_records(a.path)
    assert [r["argv"] for r in records] == [argv for _, argv in commands]
    assert [r["argv_redacted"] for r in records] == [True] * 5 + [False]
    import hashlib
    import shlex

    for record, (command, _) in zip(records, commands):
        original = json.dumps(shlex.split(command), separators=(",", ":"), ensure_ascii=False)
        assert record["argv_sha256"] == hashlib.sha256(original.encode()).hexdigest()
    raw = bh.spool_path(a.path).read_bytes()
    for secret in (b"hunter2", b"s3cr3t", b"abcdefghijklmnop1234", secret_token.encode(), b"abc\""):
        assert secret not in raw
    scratch = a.path / ".agent-flow-scratch"
    assert (scratch / ".gitignore").read_text() == "*\n"
    assert rp.git("status", "--porcelain", cwd=a.path) == ""


def test_spool_writes_the_normalized_exit_code_and_null_when_absent(rp: bh.Repo):
    """원장 #196 — 유지(spool은 `HostEvent.exit_code`를 그대로 쓴다: Claude 성공 이벤트는 `null` + `host_reported_success: true`, 실패의 `Exit code N`은 N(`failure_error`) — 0으로 채우지 않는다).

    원장 #102 — 유지(관측 hook은 PostToolUse에서 항상 exit 0이고 spool은 라우팅 전용 untrusted 기록이다).
    """
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    ok = bh.hook(rp, "spool-command-run", bh.post_bash("pytest -q", a.path), cwd=a.path)
    bad = bh.hook(rp, "spool-command-run", bh.post_bash("pytest -q", a.path, success=False), cwd=a.path)
    assert ok.returncode == 0 and bad.returncode == 0
    first, second = bh.spool_records(a.path)
    assert (first["exit_code"], first["exit_source"], first["host_reported_success"]) == (None, "none", True)
    assert (second["exit_code"], second["exit_source"], second["host_reported_success"]) == (1, "failure_error", False)
    for record in (first, second):
        assert record["host"] == "claude" and record["session_id"] == bh.SESSION
        assert record["cwd"] == str(a.path) and record["tool_use_id"] == "toolu_3"
    # Outside a managed ws nothing is spooled, and a non-command tool is ignored.
    assert bh.hook(rp, "spool-command-run", bh.post_bash("pytest -q", rp.leader, "sess-X"),
                   cwd=rp.leader).returncode == 0
    assert not bh.spool_path(rp.leader).exists()


def test_spool_concurrent_appends_never_interleave(rp: bh.Repo):
    """원장 해당 없음 — multi r1 T1·K-M5: spool은 ws당 1파일·`O_APPEND` 단일 write ≤ 4 KiB — 32개 동시 append는 교차 없이 32줄, 큰 argv는 절단 + 원문 sha256, `tool_use_id` null은 그대로(비dedup)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    long_arg = "x" * 10000

    def call(i: int):
        command = f"echo {i} {long_arg}" if i % 4 == 0 else f"echo {i}"
        return bh.hook(rp, "spool-command-run", bh.post_bash(command, a.path, tool_use_id=None), cwd=a.path)

    with concurrent.futures.ThreadPoolExecutor(max_workers=32) as pool:
        results = list(pool.map(call, range(32)))
    assert all(r.returncode == 0 for r in results)
    lines = bh.spool_path(a.path).read_bytes().splitlines()
    assert len(lines) == 32
    records = [json.loads(line) for line in lines]
    assert all(len(line) <= 4096 for line in lines)
    assert sorted(int(r["argv"][1]) for r in records) == list(range(32))
    assert sum(1 for r in records if r["argv_truncated"]) == 8
    assert all(r["tool_use_id"] is None for r in records)


def test_subagent_payloads_keep_one_binding_and_their_actor(rp: bh.Repo):
    """원장 해당 없음 — multi r1 T12·INV-7(iii): 같은 세션의 subagent(`agent_id` 3종) payload는 binding 1개(부모)만 남기고 둘째 binding을 만들지 못하며, spool에는 `agent_id`가 보존된다(귀속은 `(ws, attempt)`)."""
    a = bh.make_run(rp, 1)
    b = bh.make_run(rp, 2)
    bh.ok_bind(rp, a)
    for agent in ("agent-1", "agent-2", None):
        bh.ok_bind(rp, a, agent_id=agent)
        refused = bh.bind(rp, b, agent_id=agent)
        assert refused.returncode == 2 and "already bound" in refused.stderr
        payload = bh.post_bash("pytest -q", a.path, agent_id=agent)
        assert bh.hook(rp, "spool-command-run", payload, cwd=a.path).returncode == 0
    live = bh.live_bindings(rp)
    assert len(live) == 1 and live[0]["run"] == a.run and live[0]["session_id"] == bh.SESSION
    assert [r["agent_id"] for r in bh.spool_records(a.path)] == ["agent-1", "agent-2", None]


def test_tripwire_unreadable_file_uses_stable_sentinel(rp: bh.Repo):
    """원장 #125 — 유지(읽기 불가 파일은 빈 값이 아닌 안정 sentinel — 그 상태가 유지되는 동안 오탐이 없고, 내용 변화는 읽을 수 있게 되면 잡힌다)."""
    if os.geteuid() == 0:
        pytest.skip("root reads mode-000 files; the sentinel is covered by the af-boundary unit test")
    secret = rp.leader / "private.txt"
    secret.write_text("x\n")
    secret.chmod(0)
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    for _ in range(3):
        assert bh.tripwire(rp, "pytest -q", a.path).returncode == 0
    secret.chmod(0o600)
    secret.write_text("changed\n")
    assert bh.tripwire(rp, "pytest -q", a.path).returncode == 2


def test_tripwire_never_mutates_leader(rp: bh.Repo):
    """원장 #97 — 유지(tripwire는 탐지 전용 — leader의 작업 트리·index·HEAD·ref를 바꾸지 않는다(`reset --hard`·`checkout --force`·rescue commit 금지))."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    (rp.leader / "README.md").write_text("user edit in progress\n")
    (rp.leader / "scratch.txt").write_text("untracked\n")
    before = bh.leader_state(rp)
    for _ in range(3):
        assert bh.tripwire(rp, "pytest -q", a.path).returncode == 2
    assert bh.leader_state(rp) == before


def test_tripwire_exempts_only_ds_store(rp: bh.Repo):
    """원장 #163 — 유지(tripwire 예외는 `.DS_Store` 하나 — 그 밖의 tracked·untracked 쓰기와 실행 표면 변경은 정지 안내)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    (rp.leader / ".DS_Store").write_bytes(b"\x00\x01")
    (rp.leader / "sub").mkdir()
    (rp.leader / "sub" / ".DS_Store").write_bytes(b"\x00")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    for change in ("._DS_Store", "DS_Store", ".DS_Store.bak"):
        (rp.leader / change).write_text("x\n")
        assert bh.tripwire(rp, "ls", a.path).returncode == 2, change
        (rp.leader / change).unlink()
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    link = rp.leader / ".agent-flow" / "bin" / "af"
    link.unlink()
    link.symlink_to("/bin/true")
    surface = bh.tripwire(rp, "ls", a.path)
    assert surface.returncode == 2 and ".agent-flow/bin/af" in surface.stderr


def test_tripwire_stamp_cache_never_reduces_detection(rp: bh.Repo):
    """원장 #167 — 유지(성능 캐시는 탐지력을 줄이지 않는다 — mtime 복원 재작성은 ctime으로 드러나고, 다른 device·형식 불일치·모양이 틀린 digest의 캐시는 믿지 않는다)."""
    import hashlib

    a = bh.make_run(rp, 1)
    draft = rp.leader / "draft.txt"
    draft.write_text("v1\n")
    bh.ok_bind(rp, a)
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    cache = rp.leader / ".agent-flow" / "cache" / "tripwire-stamps.json"
    assert cache.exists() and oct(cache.parent.stat().st_mode & 0o777) == "0o700"
    stat = draft.stat()
    draft.write_text("v2\n")
    os.utime(draft, ns=(stat.st_atime_ns, stat.st_mtime_ns))
    assert bh.tripwire(rp, "ls", a.path).returncode == 2
    draft.write_text("v1\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0

    body = json.loads(cache.read_text())
    assert body["format"] == 1 and "draft.txt" in body["entries"]
    draft.write_text("v3\n")
    now = draft.stat()
    claims_v1 = {"dev": now.st_dev, "ino": now.st_ino, "size": now.st_size, "mtime_ns": now.st_mtime_ns,
                 "ctime_ns": now.st_ctime_ns, "sha256": hashlib.sha256(b"v1\n").hexdigest()}
    for poison in ({**body, "format": 999, "entries": {"draft.txt": claims_v1}},
                   {**body, "device": -1, "entries": {"draft.txt": claims_v1}},
                   {**body, "entries": {"draft.txt": {**claims_v1, "sha256": claims_v1["sha256"].upper()}}},
                   {**body, "entries": {"draft.txt": {**claims_v1, "dev": now.st_dev + 1}}}):
        cache.write_text(json.dumps(poison))
        assert bh.tripwire(rp, "ls", a.path).returncode == 2, poison
    draft.write_text("v1\n")
    cache.write_text("{broken")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0
    json.loads(cache.read_text())


def test_stamp_cache_concurrent_writers_keep_detection(rp: bh.Repo):
    """원장 #167 — 유지(stamp cache 동시 writer(k=6)는 `O_EXCL`+rename으로 멱등 — 찢긴 캐시·남은 tmp가 없고 cold와 warm 판정이 같다, multi r1 T5)."""
    a = bh.make_run(rp, 1)
    for i in range(20):
        (rp.leader / f"dirty-{i}.txt").write_text(f"{i}\n")
    bh.ok_bind(rp, a)
    cold = [r.returncode for r in _parallel(6, lambda: bh.tripwire(rp, "ls", a.path))]
    warm = [r.returncode for r in _parallel(6, lambda: bh.tripwire(rp, "ls", a.path))]
    assert cold == warm == [0] * 6
    assert [p.name for p in _cache_files(rp)] == ["tripwire-stamps.json"]
    (rp.leader / "dirty-3.txt").write_text("changed\n")
    assert [r.returncode for r in _parallel(6, lambda: bh.tripwire(rp, "ls", a.path))] == [2] * 6
    (rp.leader / ".agent-flow" / "cache" / "tripwire-stamps.json.tmp-crashed").write_text("{")
    (rp.leader / "dirty-3.txt").write_text("3\n")
    assert bh.tripwire(rp, "ls", a.path).returncode == 0


def _tamper_registration(rp: bh.Repo) -> None:
    settings = rp.leader / ".claude" / "settings.local.json"
    body = json.loads(settings.read_text())
    for blocks in body["hooks"].values():
        for block in blocks:
            for item in block["hooks"]:
                if "guard-host-worktree" in item["command"]:
                    item["command"] = item["command"].replace("guard-host-worktree", "spool-command-run")
    settings.write_text(json.dumps(body))


def test_hook_integrity_violation_is_judged_before_leader_snapshot(rp: bh.Repo):
    """원장 #100 — 유지(hook 무결성은 leader snapshot보다 먼저 기록과의 차이(치환·삭제·추가)로 판정 — 위반이면 binding·snapshot 0, install hash 세탁 없음)."""
    a = bh.make_run(rp, 1)
    recorded = ih.kit_json(rp.leader)["host_registrations"]["claude"]["digest"]
    _tamper_registration(rp)
    result = bh.bind(rp, a)
    assert result.returncode == 2 and "hook integrity" in result.stderr
    assert bh.bindings(rp) == [] and _cache_files(rp) == []
    assert ih.kit_json(rp.leader)["host_registrations"]["claude"]["digest"] == recorded
    settings = rp.leader / ".claude" / "settings.local.json"
    body = json.loads(settings.read_text())
    body["hooks"]["PreToolUse"] = []
    settings.write_text(json.dumps(body))
    assert bh.bind(rp, a).returncode == 2 and bh.bindings(rp) == []


def test_registration_file_committed_by_another_machine_is_not_an_integrity_violation(rp: bh.Repo):
    """원장 #100 — 유지(비교 대상은 managed 항목의 정규화 형태 — 다른 기계의 절대 경로가 든 공유 등록 파일·비관리 키 변경은 진단이지 위반이 아니다, U2 (5))."""
    shared = rp.leader / ".claude" / "settings.json"
    shared.write_text(json.dumps({"hooks": {"PreToolUse": [{"hooks": [
        {"type": "command", "command": "/home/colleague/repo/.git/agent-flow/kit/bin/af hook guard-host-worktree"}]}]},
        "permissions": {"allow": ["Bash(ls:*)"]}}))
    rp.git("add", "-f", ".claude/settings.json")
    rp.git("-c", "user.name=t", "-c", "user.email=t@e", "commit", "-q", "-m", "colleague settings")
    local = rp.leader / ".claude" / "settings.local.json"
    body = json.loads(local.read_text())
    body["permissions"] = {"allow": ["Bash(git status:*)"]}
    local.write_text(json.dumps(body))
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    assert bh.status(rp)["install"]["hook_integrity"] == {"state": "ok"}


def test_recovery_commands_survive_a_hook_integrity_violation(rp: bh.Repo):
    """원장 #103 — 유지(hook 무결성은 '기록과 다르면 위반'이고 자동 복구하지 않으며, 그 상태에서도 복구 명령(`status`·`continue`·`abort`)은 hook과 CLI 양쪽에서 통과)."""
    a = bh.make_run(rp, 1)
    bh.ok_bind(rp, a)
    _tamper_registration(rp)
    for command in ("af status", f"af continue --run {a.run}", f"af abort --run {a.run}"):
        assert bh.allowed(rp, bh.pre_bash(command, a.path)), command
        assert bh.tripwire(rp, command, a.path).returncode == 0
    report = bh.status(rp)
    assert report["install"]["hook_integrity"]["state"] == "failed"
    assert bh.af(rp, "continue", "--run", a.run, cwd=a.path).returncode in (0, 2)
    assert bh.af(rp, "abort", "--run", a.run, cwd=a.path).returncode == 0
    settings = json.loads((rp.leader / ".claude" / "settings.local.json").read_text())
    assert "spool-command-run" in json.dumps(settings["hooks"]["PreToolUse"])


def test_gate_rejects_project_without_valid_kit_metadata(rp: bh.Repo):
    """원장 #64 — 유지(손상·부재 kit metadata는 fail-closed — binding을 만들지 않고 판정도 하지 않으며(hook은 exit 0 + stderr 1줄, §14.1), 전진 명령은 rc 2)."""
    a = bh.make_run(rp, 1)
    kit_json = rp.common / "agent-flow" / "kit" / "kit.json"
    kit_json.write_text("{damaged")
    result = bh.bind(rp, a)
    assert result.returncode == 0 and "could not be verified" in result.stderr
    assert bh.bindings(rp) == []
    guard = bh.guard(rp, bh.pre_write(rp.leader / "x", a.path))
    assert guard.returncode == 0 and "no judgement" in guard.stderr
    assert bh.af(rp, "continue", "--run", a.run, cwd=a.path).returncode == 2
    kit_json.unlink()
    assert bh.bind(rp, a).returncode == 0 and bh.bindings(rp) == []


def test_protected_branch_guard_blocks_paths_back_to_the_leader(rp: bh.Repo):
    """원장 #169 — 유지(보호 브랜치 판정은 도구 호출의 cwd를 쓰되 leader로 되돌아오는 형태(`cd <leader>`·`git -C`·`--git-dir`·`--work-tree`)는 계속 차단)."""
    a = bh.make_run(rp, 1)

    def branch_guard(command: str, cwd: Path):
        return bh.hook(rp, "guard-protected-branch", bh.pre_bash(command, cwd), cwd=cwd)

    for command in ("git commit -m x", "git push origin HEAD", "git status && git commit -am y"):
        assert branch_guard(command, a.path).returncode == 0, command
    for command in (f"cd {rp.leader} && git commit -m x", f"git -C {rp.leader} commit -m x",
                    f"git --git-dir={rp.common} commit -m x", f"git --work-tree={rp.leader} --git-dir {rp.common} push",
                    f"(cd {rp.leader}; git push origin main)", "env FOO=1 git commit -m x"):
        cwd = rp.leader if command.startswith("env") else a.path
        result = branch_guard(command, cwd)
        assert result.returncode == 2 and "main" in result.stderr, command
    assert branch_guard("git commit -m x", rp.leader).returncode == 2
    assert branch_guard("git log --oneline", rp.leader).returncode == 0
    assert branch_guard(f"cd {a.path} && git commit -m ok", rp.leader).returncode == 0


# --- host card (1b host conformance, §32.x) ------------------------------------------------

def _card_row(repo, run: str) -> tuple[dict, list[str], int]:
    result = ih.run(repo.binary, "status", cwd=repo.leader, home=repo.home)
    lines = result.stdout.splitlines()
    row = next(r for r in json.loads(lines[0])["runs"] if r["run"] == run)
    return row, lines, result.returncode


def test_host_connection_card_is_display_only_and_keeps_status_exit_code(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(host 연결 카드는 표시만 — `status_json` 한 줄과 exit code 유지, 등급은 run 허용을 바꾸지 않는다) — 설계 §32.x `status` 카드: run 행 `host_card`는 `run.created.host_compat`과 `hook_silent`만으로 만든 한 줄이고, 기록이 없으면 `grade: unknown`, 적대적 등급 문자열도 `status_json:` 줄을 늘리지 않는다."""
    import start_helpers as sh

    rp = sh.setup(af_bin, tmp_path / "started")
    body, _ = sh.ok_start(rp)
    compat = sh.one(rp, body["run"], "run.created")["host_compat"]
    row, _, code = _card_row(rp, body["run"])
    assert code == 0
    assert row["host_card"] == (
        f"host: claude · registered · roles: session, worker, reviewer · grade: {compat['grade']} · "
        f"last verified: {compat['last_verified_version'] or 'none'} · hook silent: no")

    (tmp_path / "fixture").mkdir()
    repo = bh.setup_repo(af_bin, tmp_path / "fixture")
    run = bh.make_run(repo, 1)
    row, lines, code = _card_row(repo, run.run)
    assert row["host_card"] == "host: claude · registered · roles: worker · grade: full · last verified: 2.1.0 · hook silent: no"
    status_lines = sum(line.startswith("status_json:") for line in lines)
    for compat in ({"host": "generic", "registered": False, "roles": []},
                   {"host": "claude", "registered": True, "roles": ["worker"],
                    "grade": 'full\nstatus_json: {"forged": true}', "last_verified_version": None}):
        records = copy.deepcopy(run.records)
        records[0]["payload"]["host_compat"] = compat
        lf.write_run(repo.common, run.run, records)
        hostile_row, hostile_lines, hostile_code = _card_row(repo, run.run)
        assert hostile_code == code
        assert sum(line.startswith("status_json:") for line in hostile_lines) == status_lines
        assert not any("forged" in line for line in hostile_lines[1:])
        if compat["host"] == "generic":
            assert hostile_row["host_card"] == ("host: generic · not registered · roles: none · grade: unknown · "
                                                "last verified: none · hook silent: no")
