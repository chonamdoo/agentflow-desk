"""Host event normalization guards (design §2 Host → Control, §8.2, §9; R12 r1 §3.3 rules 1–8).

``HostEvent`` is the only way a host payload reaches the core. These guards
drive ``af host normalize --host <h>`` (stdin = the raw hook payload) and
read the normalized event. The hook binaries of PR 5 call the same adapter
function; until then this read-only view is the black-box surface.
"""

from __future__ import annotations

import hashlib
import json
import itertools
from pathlib import Path

import pytest

import host_cli as hc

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
