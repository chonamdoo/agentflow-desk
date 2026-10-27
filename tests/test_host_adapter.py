"""Host adapter declaration and exit-cause guards (design §3 Host adapter, §8.2, §5 `worker.exited`; G-P3).

``af host capabilities --host <h>`` prints the adapter's declaration
(closed host enum, 1a adapters, roles, registration, render placement,
usage source). ``af host collect`` normalizes a spawned CLI's end of run
into ``worker.exited{exit_code, cause, result_subtype, num_turns,
duration_api_ms}``.
"""

from __future__ import annotations

from pathlib import Path

import pytest

import host_cli as hc

KNOWN_HOSTS = ["claude", "codex", "omp", "pi", "generic"]


def test_adapter_capabilities_are_declared_per_role(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §3 Host adapter·§8.2(닫힌 host enum, 1a adapter `{claude, generic}`, 역할별 capability, 등록 선언, render placement, usage 원천).

    Claude registers machine-locally in ``.claude/settings.local.json``
    (repo-root scope, no exclude needed), maps PostToolUse *and*
    PostToolUseFailure, injects render as a user message and observes usage
    from its transcript. generic registers nothing, injects through stdout
    only, observes no usage and lists what it loses (``degraded_delta``).
    No role refuses a session host.
    """
    claude = hc.capabilities(af_bin, tmp_path, "claude")
    generic = hc.capabilities(af_bin, tmp_path, "generic")
    for caps in (claude, generic):
        assert caps["known_hosts"] == KNOWN_HOSTS
        assert caps["adapters_1a"] == ["claude", "generic"]
        assert caps["roles"]["session"]["required"] == []
        assert caps["roles"]["session"]["available"] is True
        for role in caps["roles"].values():
            assert set(role) == {"required", "optional", "available"}
            assert role["available"] == (set(role["required"]) <= set(caps["provides"]))

    assert claude["host"] == "claude"
    assert claude["registration"] == [
        {
            "file": ".claude/settings.local.json",
            "form": "machine_local",
            "scope": "repo_root",
            "local_only": True,
            "exclude_needed": False,
            "skill_links": [],
        }
    ]
    assert {"pre_tool", "post_tool", "post_tool_failure", "stop", "session_start", "pre_compact"} <= set(
        claude["events"]
    )
    assert "prompt_submit" not in claude["events"]  # 1b, conditional (R11 D-R19)
    assert claude["command_tools"] == ["Bash"]
    assert claude["inject_render"]["placement"] == "user_message"
    assert claude["usage"] == "transcript"
    assert claude["session_id"] == "payload"
    assert claude["block_signal"] == "exit_2_stderr"
    assert claude["roles"]["reviewer"]["available"] is True
    assert claude["degraded_delta"] == []
    for caps in (claude, generic):
        limits = caps["limits"]
        assert set(limits) == {"payload_bytes", "transcript_bytes", "output_lines"}
        assert all(type(v) is int and v > 0 for v in limits.values())
    assert isinstance(claude["provider_error_kinds"], dict) and claude["provider_error_kinds"]
    assert generic["provider_error_kinds"] == {}

    assert generic["host"] == "generic"
    assert generic["registration"] == []
    assert generic["events"] == []
    assert generic["inject_render"]["placement"] == "stdout_path"
    assert generic["usage"] is None
    assert generic["session_id"] is None
    assert generic["block_signal"] is None
    assert generic["roles"]["reviewer"]["available"] is False
    assert {"pre_block", "tripwire", "spool", "binding", "render_reinject", "usage_budget"} <= set(
        generic["degraded_delta"]
    )


@pytest.mark.parametrize("verb", ("normalize", "collect", "capabilities"))
@pytest.mark.parametrize("host", ("codex", "omp", "pi", "unknown", "", "Claude", "claude "))
def test_hosts_without_a_1a_adapter_are_refused(af_bin: Path, tmp_path: Path, verb: str, host: str):
    """원장 해당 없음 — 설계 §8.2(1a adapter는 Claude·generic뿐; Codex·OMP는 1b 캡처 뒤 — 추측 adapter 없음, rc 2·출력 0)."""
    result = hc.af(af_bin, tmp_path, "host", verb, "--host", host, stdin=b"{}")
    assert result.returncode == 2
    assert result.stdout == b""
    assert hc.tree(tmp_path) == []


@pytest.mark.parametrize(
    "args",
    (
        ["host"],
        ["host", "normalize"],
        ["host", "normalize", "--host"],
        ["host", "normalize", "--host", "claude", "extra"],
        ["host", "normalize", "--host", "claude", "--host", "claude"],
        ["host", "collect", "--host", "claude", "--exit-code", "x"],
        ["host", "collect", "--host", "claude", "--exit-code", "1", "--signal", "9"],
        ["host", "transcript", "--host", "claude"],
        ["host", "norm", "--host", "claude"],
    ),
)
def test_host_commands_match_exactly(af_bin: Path, tmp_path: Path, args):
    """원장 해당 없음 — 설계 §6(명령은 정확히 일치; 축약·중복·여분 인자는 rc 2, stdout 없음, 쓰기 0)."""
    result = hc.af(af_bin, tmp_path, *args)
    assert result.returncode == 2
    assert result.stdout == b""
    assert hc.tree(tmp_path) == []


def _result(subtype: str, is_error: bool = False) -> dict:
    return {"type": "result", "subtype": subtype, "is_error": is_error, "num_turns": 4, "duration_api_ms": 900}


@pytest.mark.parametrize(
    ("lines", "flags", "expected"),
    (
        ([_result("success")], ["--exit-code", "0"], (0, "completed", "success", 4, 900)),
        ([_result("error_max_turns", True)], ["--exit-code", "1"], (1, "max_turns", "error_max_turns", 4, 900)),
        ([_result("error_max_budget_usd", True)], ["--exit-code", "1"], (1, "budget", "error_max_budget_usd", 4, 900)),
        (
            [_result("error_max_structured_output_retries", True)],
            ["--exit-code", "1"],
            (1, "structured_output_missing", "error_max_structured_output_retries", 4, 900),
        ),
        ([_result("error_during_execution", True)], ["--exit-code", "1"], (1, "unknown", "error_during_execution", 4, 900)),
        ([_result("success")], ["--signal", "9"], (None, "signal", "success", 4, 900)),
        ([], ["--signal", "15"], (None, "signal", None, None, None)),
        ([], ["--exit-code", "0"], (0, "unknown", None, None, None)),
        ([], [], (None, "unknown", None, None, None)),
        (
            [{"type": "system", "subtype": "api_retry", "error_status": 529, "error": "overloaded"}],
            ["--exit-code", "1"],
            (1, "provider_error", None, None, None),
        ),
        ([_result("a-new-subtype")], ["--exit-code", "0"], (0, "unknown", None, 4, 900)),
        ([_result("success")], ["--exit-code", "1"], (1, "unknown", "success", 4, 900)),
        ([_result("success")], [], (None, "unknown", "success", 4, 900)),
        ([_result("success", True)], ["--exit-code", "0"], (0, "provider_error", "success", 4, 900)),
    ),
    ids=(
        "success", "max-turns", "budget", "structured", "during-execution", "signal-after-result",
        "signal", "no-result", "nothing", "provider", "unknown-subtype",
        "success-but-exit-1", "success-exit-unobserved", "success-is-error",
    ),
)
def test_worker_exit_cause_is_normalized_from_result_subtype_and_signal(af_bin: Path, tmp_path: Path, lines, flags, expected):
    """원장 해당 없음 — 설계 §5 `worker.exited`·product-gaps G-P3(종료 원인 정규화: result subtype·signal·provider 관측; `completed`는 result `success` ∧ 관측된 exit 0일 때만 — 어긋나거나 exit 미관측이면 `unknown`, v2.10.3)."""
    out = hc.collect(af_bin, tmp_path, lines, *flags)
    exited = out["exited"]
    assert set(exited) == {"exit_code", "cause", "result_subtype", "num_turns", "duration_api_ms"}
    assert (
        exited["exit_code"],
        exited["cause"],
        exited["result_subtype"],
        exited["num_turns"],
        exited["duration_api_ms"],
    ) == expected
