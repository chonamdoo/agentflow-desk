"""Provider error observation guards (design §5 `provider.error`, product-gaps G-P1; ledger #318).

``provider.error.category`` comes from a diagnostic *source* — the result
event, an ``api_retry`` event, the transcript's structured error — and never
from numbers in a body. The guards feed ``af host collect --host claude``
the stream a spawned ``claude -p --output-format stream-json`` would print
(hand-written in the documented shape) and ``af host transcript`` a session
transcript.

Also the sandbox output-limit guard (design §9, §20.2 PR 8, ledger #186).
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import host_cli as hc
from sandbox_helpers import Layout, installed_layout, shell


ERROR_KEYS = {"category", "retry_after_s", "request_id", "observed_from"}


def _retry(status, error, delay_ms=None, **extra) -> dict:
    event = {"type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10, "session_id": "s1"}
    event.update({"error_status": status, "error": error})
    if delay_ms is not None:
        event["retry_delay_ms"] = delay_ms
    event.update(extra)
    return event


def _text(text: str) -> dict:
    return {"type": "assistant", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": text}]}}


def _tool_result(text: str) -> dict:
    return {"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": text}]}}


def _result(subtype="success", is_error=False, text="done", **extra) -> dict:
    event = {"type": "result", "subtype": subtype, "is_error": is_error, "num_turns": 3, "duration_api_ms": 1200,
             "session_id": "s1"}
    if text is not None:
        event["result"] = text
    event.update(extra)
    return event


BODY_NUMBERS = (
    "429 too many requests; rate limit resets in 5 minutes",
    "HTTP 429 Too Many Requests",
    "API Error: 429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\"}}",
    "API Error: 529 overloaded_error",
    "status code: 503",
    "You've hit your limit. Usage limit resets in 5 minutes.",
    'Traceback ...\n  File "x.py", line 429, in main\nValueError: bad',
    "unexpected status 429 of 500 cases",
)


@pytest.mark.parametrize("text", BODY_NUMBERS)
def test_provider_error_category_requires_diagnostic_source_not_body_numbers(af_bin: Path, tmp_path: Path, text: str):
    """원장 #318 — 유지(본문의 일반 숫자 429·529는 rate limit·overload가 아니다; category 원천은 result subtype·`api_retry`·exit code·transcript, G-P1).

    The same words in assistant text, tool output, the result body or a
    non-JSON line produce no ``provider.error``; the run exits ``completed``.
    """
    lines = [_text(text), _tool_result(text), text, _result(text=text)]
    out = hc.collect(af_bin, tmp_path, lines, "--exit-code", "0")
    assert out["provider_errors"] == []
    assert out["exited"]["cause"] == "completed"


@pytest.mark.parametrize(
    ("event", "expected"),
    (
        (_retry(429, "rate_limit", 30000), ("rate_limit", 30)),
        (_retry(429, None, 1500), ("rate_limit", 2)),
        (_retry(529, "overloaded"), ("overloaded", None)),
        (_retry(500, "server_error"), ("server_error", None)),
        (_retry(503, None), ("server_error", None)),
        (_retry(401, "authentication_failed"), ("auth", None)),
        (_retry(None, "authentication_failed"), ("auth", None)),
        (_retry(None, "billing_error"), ("spend_cap", None)),
        (_retry(None, "rate_limit"), ("rate_limit", None)),
        (_retry(404, None), ("model_not_found", None)),
        (_retry(None, None), ("unknown", None)),
        (_retry("429", "weird"), ("unknown", None)),
    ),
    ids=(
        "429", "429-no-error", "529", "500", "503", "401", "auth-word", "billing", "rate-word",
        "404", "bare", "string-status",
    ),
)
def test_api_retry_events_classify_by_structured_fields(af_bin: Path, tmp_path: Path, event: dict, expected):
    """원장 #318 — 유지(실제 진단은 식별한다: 구조화된 `error_status`·`error` 필드만 category 입력, G-P1)."""
    out = hc.collect(af_bin, tmp_path, [event, _result()], "--exit-code", "0")
    assert len(out["provider_errors"]) == 1
    error = out["provider_errors"][0]
    assert set(error) == ERROR_KEYS
    assert (error["category"], error["retry_after_s"]) == expected
    assert error["observed_from"] == "api_retry"


def test_error_result_without_a_structured_status_is_unknown_not_guessed(af_bin: Path, tmp_path: Path):
    """원장 #318 — 유지(`is_error` result의 본문 숫자로 category를 추측하지 않는다 — `unknown`은 비소비 `provider_unavailable`, §32.2)."""
    out = hc.collect(
        af_bin, tmp_path, [_result(is_error=True, text="API Error: 429 rate_limit_error")], "--exit-code", "1"
    )
    assert out["provider_errors"] == [
        {"category": "unknown", "retry_after_s": None, "request_id": None, "observed_from": "result"}
    ]
    assert out["exited"]["cause"] == "provider_error"


def test_transcript_errors_classify_by_the_structured_error_field(af_bin: Path, tmp_path: Path):
    """원장 #318 — 유지(host 세션 transcript의 API 오류는 구조화된 `error` 필드로만 분류; 본문 숫자 무시, G-P1 host 세션 관측)."""
    def api_error(ts: str, error, text: str, request_id=None) -> dict:
        entry = {
            "type": "assistant",
            "isApiErrorMessage": True,
            "timestamp": ts,
            "message": {"id": f"x{ts}", "model": "<synthetic>", "role": "assistant",
                        "content": [{"type": "text", "text": text}]},
        }
        if error is not None:
            entry["error"] = error
        if request_id is not None:
            entry["requestId"] = request_id
        return entry

    entries = [
        api_error("2026-10-27T10:01:00Z", "rate_limit", "API Error: 500", "req_1"),
        api_error("2026-10-27T10:02:00Z", "server_error", "API Error: 429 Too Many Requests"),
        api_error("2026-10-27T10:03:00Z", None, "API Error: 429"),
        api_error("2026-10-27T11:03:00Z", "rate_limit", "outside the window"),
        _text("HTTP 429 Too Many Requests") | {"timestamp": "2026-10-27T10:04:00Z"},
    ]
    path = tmp_path / "t.jsonl"
    path.write_text("".join(json.dumps(e) + "\n" for e in entries), "utf-8")
    out = hc.transcript(af_bin, tmp_path, path, "2026-10-27T10:00:00Z", "2026-10-27T10:30:00Z")
    assert out["provider_errors"] == [
        {"category": "rate_limit", "retry_after_s": None, "request_id": "req_1", "observed_from": "transcript"},
        {"category": "server_error", "retry_after_s": None, "request_id": None, "observed_from": "transcript"},
        {"category": "unknown", "retry_after_s": None, "request_id": None, "observed_from": "transcript"},
    ]


# --- §5 provider.error rules (ii)–(vi), v2.10.3 --------------------------------------------


@pytest.mark.parametrize(
    ("result", "expected_error", "expected_cause"),
    (
        (_result("error_during_execution", True, None, error_status=429), "rate_limit", "provider_error"),
        (_result("error_during_execution", True, None, error="rate_limit_error"), "rate_limit", "provider_error"),
        (_result("success", True, "x", error="overloaded_error"), "overloaded", "provider_error"),
        (_result("success", True, "x", error_status=529, error="rate_limit"), "overloaded", "provider_error"),
        (_result("error_during_execution", True, None, error="context_limit"), "context_limit", "context_limit"),
        (_result("error_max_turns", True, None, error_status=429), None, "max_turns"),
        (_result("error_max_budget_usd", True, None, error="rate_limit"), None, "budget"),
        (_result("error_during_execution", True, None), None, "unknown"),
    ),
    ids=(
        "during-execution-429", "during-execution-kind", "success-error-kind", "status-wins",
        "context-limit", "max-turns-is-a-cause", "budget-is-a-cause", "no-structured-field",
    ),
)
def test_error_results_classify_by_structured_fields_regardless_of_subtype(
    af_bin: Path, tmp_path: Path, result: dict, expected_error, expected_cause: str
):
    """원장 #318 — 유지(오류 result는 subtype과 무관하게 구조화 필드(`error_status`·`error`)로 `provider.error`를 만든다; 턴·예산 상한 subtype은 `worker.exited.cause`로만, 설계 §5 규칙 (ii))."""
    out = hc.collect(af_bin, tmp_path, [result], "--exit-code", "1")
    if expected_error is None:
        assert out["provider_errors"] == []
    else:
        assert out["provider_errors"] == [
            {"category": expected_error, "retry_after_s": None, "request_id": None, "observed_from": "result"}
        ]
    assert out["exited"]["cause"] == expected_cause


def test_consuming_categories_never_fall_to_unknown(af_bin: Path, tmp_path: Path):
    """원장 #318 — 유지(소비 범주 `context_limit`·`max_output_tokens`·`invalid_output`은 adapter 소유 host 값 대응표로 보존 — `unknown`(비소비)으로 떨어지면 attempt 처분이 바뀐다, 설계 §5 규칙 (iii)).

    The adapter's declared table equals the fixture; every listed host value
    maps the same way through ``api_retry``, error results and transcript
    API-error entries; unlisted values are ``unknown``.
    """
    table = hc.fixture("claude_error_kinds.json")
    kinds, unmapped = table["kinds"], table["unmapped"]
    assert hc.capabilities(af_bin, tmp_path, "claude")["provider_error_kinds"] == kinds
    assert {"context_limit", "max_output_tokens", "invalid_output"} <= set(kinds.values())

    values = [*kinds, *unmapped]
    expected = [kinds.get(value, "unknown") for value in values]
    retries = hc.collect(af_bin, tmp_path, [_retry(None, value) for value in values] + [_result()], "--exit-code", "0")
    assert [e["category"] for e in retries["provider_errors"]] == expected
    for value, category in zip(values, expected):
        out = hc.collect(
            af_bin, tmp_path, [_result("error_during_execution", True, None, error=value)], "--exit-code", "1"
        )
        assert [e["category"] for e in out["provider_errors"]] == [category], value

    entries = [
        {"type": "assistant", "isApiErrorMessage": True, "error": value, "timestamp": f"2026-10-27T10:{i:02d}:00Z",
         "message": {"id": f"e{i}", "model": "<synthetic>", "role": "assistant", "content": []}}
        for i, value in enumerate(values)
    ]
    path = tmp_path / "t.jsonl"
    path.write_text("".join(json.dumps(e) + "\n" for e in entries), "utf-8")
    out = hc.transcript(af_bin, tmp_path, path, "2026-10-27T10:00:00Z", "2026-10-27T11:00:00Z")
    assert [e["category"] for e in out["provider_errors"]] == expected


ASSISTANT = {"type": "assistant", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "par"}]}}
TORN = '{"type": "assistant", "message": {"id": "m2", "role": "assistant", "content": [{"type": "te'


@pytest.mark.parametrize(
    ("lines", "tail", "flags"),
    (
        ([ASSISTANT], "", ["--exit-code", "1"]),
        ([], TORN, ["--exit-code", "1"]),
        ([{"type": "system", "subtype": "init"}, ASSISTANT], TORN, ["--exit-code", "137"]),
    ),
    ids=("assistant-then-exit", "torn-last-line", "torn-after-assistant"),
)
def test_partial_response_without_a_result_is_response_incomplete(af_bin: Path, tmp_path: Path, lines, tail, flags):
    """원장 해당 없음 — 설계 §5 provider.error 규칙 (iv)(assistant 응답이 시작됐는데 terminal result 없이 비정상 종료 — 잘린 마지막 줄 포함 — 는 `response_incomplete, observed_from: exit_code`, 비소비)."""
    out = hc.collect(af_bin, tmp_path, lines, *flags, tail=tail)
    assert out["provider_errors"] == [
        {"category": "response_incomplete", "retry_after_s": None, "request_id": None, "observed_from": "exit_code"}
    ]
    assert out["exited"]["cause"] == "provider_error"


@pytest.mark.parametrize(
    ("lines", "tail", "flags", "cause"),
    (
        ([ASSISTANT], TORN, ["--signal", "15"], "signal"),
        ([ASSISTANT], "", ["--signal", "9"], "signal"),
        ([], "", ["--exit-code", "0"], "unknown"),
        ([], "", ["--exit-code", "1"], "unknown"),
        (["plain text on stdout", "HTTP 429"], "", ["--exit-code", "1"], "unknown"),
        ([ASSISTANT], "", [], "unknown"),
        ([ASSISTANT], "", ["--exit-code", "0"], "unknown"),
        ([ASSISTANT, _result()], "", ["--exit-code", "1"], "unknown"),
    ),
    ids=(
        "cancel-signal-torn", "timeout-signal", "empty-exit-0", "exit-code-only", "text-only",
        "exit-unobserved", "assistant-exit-0", "result-then-exit-1",
    ),
)
def test_cancel_empty_output_and_bare_exit_codes_make_no_provider_error(
    af_bin: Path, tmp_path: Path, lines, tail, flags, cause: str
):
    """원장 해당 없음 — 설계 §5 provider.error 규칙 (iv)(v)(제어기 cancel·timeout(signal)·정상 빈 출력·스트림 없는 exit code 단독은 `provider.error`를 만들지 않는다 — crash를 비소비로 오분류하지 않음)."""
    out = hc.collect(af_bin, tmp_path, lines, *flags, tail=tail)
    assert out["provider_errors"] == []
    assert out["exited"]["cause"] == cause


def test_lone_surrogates_do_not_drop_result_events(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 규칙 (vi)(collect 진입점도 짝 없는 surrogate를 U+FFFD로 치환 — `error_max_turns`의 cause·subtype이 보존된다)."""
    line = '{"type": "result", "subtype": "error_max_turns", "is_error": true, "num_turns": 9, "result": "x \\udc00"}'
    out = hc.collect(af_bin, tmp_path, [line], "--exit-code", "1")
    assert out["exited"]["cause"] == "max_turns"
    assert out["exited"]["result_subtype"] == "error_max_turns"
    assert out["exited"]["num_turns"] == 9
    retry = '{"type": "system", "subtype": "api_retry", "error_status": 429, "error": "rate_limit \\ud800"}'
    out = hc.collect(af_bin, tmp_path, [retry], "--exit-code", "1")
    assert [e["category"] for e in out["provider_errors"]] == ["rate_limit"]


@pytest.mark.parametrize(("delay_ms", "seconds"), ((30000, 30), (999, 1), (1000, 1), (1001, 2), (0, 0)))
def test_retry_delay_milliseconds_become_seconds(af_bin: Path, tmp_path: Path, delay_ms: int, seconds: int):
    """원장 해당 없음 — 설계 §5 `provider.error.retry_after_s`(Claude `api_retry.retry_delay_ms`는 ms — 올림한 초로 변환, ms를 그대로 초로 쓰지 않는다)."""
    out = hc.collect(af_bin, tmp_path, [_retry(429, "rate_limit", delay_ms)], "--exit-code", "1")
    assert out["provider_errors"][0]["retry_after_s"] == seconds


def test_oversized_stream_is_too_large_not_a_crash(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.2(입력 크기 상한: 초과 stream은 관측 없음 + `too_large`, 패닉 없음, 추측 0)."""
    limit = hc.capabilities(af_bin, tmp_path, "claude")["limits"]["payload_bytes"]
    raw = (json.dumps(_retry(429, "rate_limit")) + "\n").encode()
    raw += b" " * (limit + 1 - len(raw))
    out = hc.body(hc.af(af_bin, tmp_path, "host", "collect", "--host", "claude", "--exit-code", "1", stdin=raw))
    assert out["too_large"] is True
    assert out["provider_errors"] == []
    assert out["exited"]["cause"] == "unknown"
    small = hc.collect(af_bin, tmp_path, [_retry(429, "rate_limit")], "--exit-code", "1")
    assert small["too_large"] is False



@pytest.mark.parametrize(
    "subtype", ("error_max_turns", "error_max_budget_usd", "error_max_structured_output_retries")
)
@pytest.mark.parametrize(
    "fields",
    ({"error_status": 429}, {"error": "rate_limit"}, {"error_status": 529, "error": "overloaded_error"}),
    ids=("status", "kind", "both"),
)
def test_limit_subtypes_never_make_a_provider_error(af_bin: Path, tmp_path: Path, subtype: str, fields: dict):
    """원장 #318 — 유지(상한 subtype 3종은 구조화 필드가 붙어도 `provider.error`를 만들지 않는다 — 소비 상한 종료에 비소비 장애가 섞이지 않는다, 설계 §5 (ii) b37fa8c)."""
    out = hc.collect(af_bin, tmp_path, [_result(subtype, True, None, **fields)], "--exit-code", "1")
    assert out["provider_errors"] == []
    assert out["exited"]["cause"] == {
        "error_max_turns": "max_turns",
        "error_max_budget_usd": "budget",
        "error_max_structured_output_retries": "structured_output_missing",
    }[subtype]


@pytest.mark.parametrize(
    ("lines", "tail"),
    (
        ([], '{"type": "user", "message": {"role": "user", "content": "assistant", "x":'),
        ([], '{"type": "system", "subtype": "init", "note": "assistant", "x":'),
        ([], '{"message": {"type": "assistant", "content": "assistant"}, "type": "us'),
        ([], '{"type": "stream_event", "event": {"type": "ping", "x": "assistant'),
        ([{"type": "stream_event", "event": {"type": "ping"}}], ""),
        ([{"type": "stream_event", "event": {"type": "message_stop"}}], ""),
        ([{"type": "user", "message": {"role": "user", "content": "assistant"}}], ""),
        ([], '{"x": "{\\"type\\": \\"assistant\\"", "y":'),
    ),
    ids=(
        "torn-user-with-assistant-text", "torn-system", "nested-type-only", "torn-ping",
        "ping-only", "message-stop", "user-line", "type-inside-a-string",
    ),
)
def test_response_start_is_structural_not_textual(af_bin: Path, tmp_path: Path, lines, tail):
    """원장 #318 — 유지(부분 응답의 "응답 시작"은 최상위 `type`과 adapter 대응표의 `stream_event` 종류로만 판정 — 본문 문자열 "assistant"·`ping`은 근거가 아니다, 설계 §5 (iv)(v))."""
    out = hc.collect(af_bin, tmp_path, lines, "--exit-code", "1", tail=tail)
    assert out["provider_errors"] == []
    assert out["exited"]["cause"] == "unknown"


@pytest.mark.parametrize(
    ("lines", "tail"),
    (
        ([], '{"session_id": "s1", "type": "assistant", "message": {"id": "m'),
        ([], '{"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"te'),
        ([{"type": "stream_event", "event": {"type": "message_start"}}], ""),
        ([{"type": "stream_event", "event": {"type": "content_block_start"}}], ""),
    ),
    ids=("torn-assistant-type-not-first", "torn-delta", "message-start", "content-block-start"),
)
def test_structural_response_start_without_result_is_response_incomplete(af_bin: Path, tmp_path: Path, lines, tail):
    """원장 해당 없음 — 설계 §5 (iv)(최상위 `type`이 첫 키가 아니어도 토큰 단위로 찾는다; 응답 시작 `stream_event` 종류는 adapter 대응표)."""
    caps = hc.capabilities(af_bin, tmp_path, "claude")
    assert caps["response_start_events"] == ["content_block_delta", "content_block_start", "message_start"]
    out = hc.collect(af_bin, tmp_path, lines, "--exit-code", "1", tail=tail)
    assert [e["category"] for e in out["provider_errors"]] == ["response_incomplete"]


# --- review diff base pinned at start (PR 9; #208) ---------------------------------------------

import install_helpers as ih  # noqa: E402
import start_helpers as sh  # noqa: E402


def test_review_diff_base_is_pinned_base_oid_not_stale_local_base(af_bin, tmp_path: Path):
    """원장 #208 — 변경(r2 G11: 새 int ws는 profile base OID; `--reuse-existing-worktree` 채택 시에만 v1 규칙(선언 base와 그 upstream 후보 중 가장 descendant인 merge-base)을 start에서 1회 적용해 OID·`base_selected_by` pin, 이후 live 재해석 없음)."""
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": "[project]\nname = \"x\"\n"})
    c1 = rp.git("rev-parse", "HEAD")
    fresh, _ = sh.ok_start(rp)
    created = sh.one(rp, fresh["run"], "run.created")
    assert (created["integration_base_oid"], created["base_selected_by"]) == (c1, "profile")
    sh.af(rp, "abort", "--run", fresh["run"])

    # The upstream moved ahead of the stale local base; the feature branch started from it.
    feeder = ih.linked_worktree(rp.leader, tmp_path / "feeder", "feeder")
    c2 = rp.commit(feeder, "upstream.txt", "u\n", "upstream")
    rp.git("update-ref", "refs/remotes/origin/main", c2)
    rp.git("config", "branch.main.remote", "origin")
    rp.git("config", "branch.main.merge", "refs/heads/main")
    feature = tmp_path / "feature"
    rp.git("worktree", "add", "-q", "-b", "feature", str(feature), c2)
    rp.commit(feature, "work.txt", "w\n", "work")
    reused, _ = sh.ok_start(rp, "--reuse-existing-worktree", cwd=feature)
    created = sh.one(rp, reused["run"], "run.created")
    assert (created["integration_base_oid"], created["base_selected_by"]) == (c2, "reuse_merge_base")
    # Later moves of either candidate never re-resolve the pinned base.
    c3 = rp.commit(feeder, "more.txt", "m\n", "more")
    rp.git("update-ref", "refs/remotes/origin/main", c3)
    sh.af(rp, "continue", "--run", reused["run"], cwd=feature)
    assert sh.one(rp, reused["run"], "run.created")["integration_base_oid"] == c2
LIMIT = 1024
FLOOD = "i=0; while [ $i -lt 2000 ]; do printf 'fixture-output-line-%04d-padding-padding\\n' $i; i=$((i+1)); done"


@pytest.fixture
def layout(af_bin: Path, tmp_path: Path) -> Layout:
    return installed_layout(af_bin, tmp_path)


@pytest.mark.parametrize("profile", ("reviewer", "verify"))
def test_output_limit_does_not_override_exit_status_or_timeout(af_bin: Path, layout: Layout, profile: str):
    """원장 #186 — 유지(출력 한계 초과 표시는 대기 루프가 판정한 returncode·timed_out을 덮지 않는다; v1 guard 없음 → v2 신규).

    Three runs with the same output limit: flood then exit 3, flood then hang
    past the timeout, and a quiet exit 0. The truncation flag is independent
    of the exit code and of ``timed_out``, captured output never exceeds the
    limit per stream, and a flooding process is not killed for its output.
    """
    flood_exit = shell(af_bin, profile, layout, f"{FLOOD}; {FLOOD} >&2; exit 3", timeout_ms=20000, output_limit=LIMIT)
    assert flood_exit["exit_code"] == 3
    assert flood_exit["signal"] is None
    assert flood_exit["timed_out"] is False
    assert flood_exit["output_truncated"] is True
    assert 0 < len(flood_exit["stdout"].encode()) <= LIMIT
    assert 0 < len(flood_exit["stderr"].encode()) <= LIMIT
    assert flood_exit["stdout"].startswith("fixture-output-line-0000")

    flood_hang = shell(af_bin, profile, layout, f"{FLOOD}; sleep 30", timeout_ms=1500, output_limit=LIMIT)
    assert flood_hang["timed_out"] is True
    assert flood_hang["exit_code"] is None
    assert flood_hang["signal"] == 15
    assert flood_hang["output_truncated"] is True

    quiet = shell(af_bin, profile, layout, "printf fixture-quiet; exit 0", timeout_ms=20000, output_limit=LIMIT)
    assert quiet["exit_code"] == 0
    assert quiet["timed_out"] is False
    assert quiet["output_truncated"] is False
    assert quiet["stdout"] == "fixture-quiet"


# --- two independent approvals (design §4.1·§9 완료 의미, §20.2 PR 11 — fixture ledger) -------

import graph_helpers as gh  # noqa: E402
import ledger_fixture as lf  # noqa: E402


def test_done_requires_two_independent_approvals(af_bin: Path, tmp_path: Path):
    """원장 #30 — 유지(review·done 승인에는 독립 reviewer verdict 2개 이상 — reviewer 1명의 approve·같은 reviewer의 반복 approve로는 진행하지 않는다; V10 `min_approvals < 2` 선언 거부는 validator 몫) — fixture ledger(실 reviewer launcher는 PR 12)."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    run.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    assert run.decision() == {"decision": "review"}
    run.add(gh.review(lf.SHA_B), gh.spec_met(lf.SHA_B), gh.integrity(lf.SHA_B))
    assert run.decision() == {"decision": "review"}
    run.add(gh.review(lf.SHA_B))  # the same reviewer again
    assert run.decision() == {"decision": "review"}
    # An approval for another sha (or with a foreign tree_hash) is not this review's.
    other = gh.review(lf.SHA_B, reviewer="fixture-b")
    other["payload"]["tree_hash"] = lf.SHA_A
    run.add(gh.review(lf.SHA_C, reviewer="fixture-b"), other)
    assert run.decision() == {"decision": "review"}
    assert "run.done" not in run.types()
    run.add(gh.review(lf.SHA_B, reviewer="fixture-b"))
    assert run.decision() == {"decision": "done"}
    assert run.types()[-1] == "run.done"
    # A done node with one approval is done_unmet{review}.
    run2 = gh.Run(af_bin, repo, 2, gh.at_work())
    run2.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    run2.decision()
    run2.add(gh.review(lf.SHA_B), gh.spec_met(lf.SHA_B),
             lf.edge_taken("i5", "approve", "spec_check", "i6"),
             lf.rec("spec.checked", {"result": "met", "missing": []}),
             lf.edge_taken("i6", "met", "done", "i7"))
    assert run2.decision() == {"decision": "blocked", "reason": "done_unmet", "missing": ["review", "integrity"]}



def test_review_judges_only_a_verified_sha_and_waits_for_its_verify(af_bin: Path, tmp_path: Path):
    """원장 #30 — 유지 — 설계 §10.1 review requires v2.10.14(PR 11 리뷰 M1): review는 최신 tree `(sha, tree_hash)`의 green verify가 있을 때만 판정한다 — review 중 새 commit이면 그 sha의 verify를 기다리고(plan·review round 소비 0), 새 sha의 verify가 `fail`이면 `request-changes`(→ work)."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    run.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    assert run.decision() == {"decision": "review"}
    run.add(gh.tree(lf.SHA_C), gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"))
    run.cont()
    assert run.replay()[1]["final"] == {"decision": "verify", "sha": lf.SHA_C, "stacks": ["default"]}
    assert not any(e["key"] == "approve" for e in run.edges())
    assert "spec.checked" not in run.types()
    run.add(gh.verify(lf.SHA_C))
    run.decision()
    assert any(e["key"] == "approve" for e in run.edges())
    # A failing verify of the late commit sends the review back to work.
    failing = gh.Run(af_bin, repo, 2, gh.at_work())
    failing.add(gh.tree(lf.SHA_B), lf.edge_taken("i3", "exited", "verify", "i4"), gh.verify(lf.SHA_B))
    assert failing.decision() == {"decision": "review"}
    failing.add(gh.tree(lf.SHA_C), gh.verify(lf.SHA_C, "fail"))
    assert failing.decision() == {"decision": "render"}
    assert (failing.edges()[-1]["key"], failing.edges()[-1]["to_path"]) == ("request-changes", "work")


def test_review_receipts_bind_by_the_sha_tree_hash_pair(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §9·INV-5 v2.10.13·v2.10.14(PR 11 리뷰 M4): tree에 `tree_hash`가 있으면 review·done도 verify와 같이 `(sha, tree_hash)` 쌍으로만 receipt를 채택한다."""
    repo = gh.repo(af_bin, tmp_path)
    tree_hash = "e" * 40
    run = gh.Run(af_bin, repo, 1, gh.at_work())
    tree = gh.tree(lf.SHA_B)
    tree["payload"]["tree_hash"] = tree_hash
    run.add(tree, lf.edge_taken("i3", "exited", "verify", "i4"), lf.evidence_verify(lf.SHA_B, tree_hash=tree_hash))
    assert run.decision() == {"decision": "review"}
    pair = [gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b")]
    for r in pair:
        r["payload"]["tree_hash"] = tree_hash
    run.add(gh.review(lf.SHA_B, reviewer="fixture-c"), *pair)  # fixture-c binds to sha, not the pair
    run.decision()
    assert any(e["key"] == "approve" for e in run.edges())
    adopted = {r["payload"]["receipt_ref"] for r in run.records() if r["type"] == "node.adopted"}
    reviews = [r["seq"] for r in run.records() if r["type"] == "evidence.review"]
    assert f"seq:{reviews[0]}" not in adopted and {f"seq:{s}" for s in reviews[1:]} <= adopted
