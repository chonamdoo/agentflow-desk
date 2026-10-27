"""Provider error observation guards (design §5 `provider.error`, product-gaps G-P1; ledger #318).

``provider.error.category`` comes from a diagnostic *source* — the result
event, an ``api_retry`` event, the transcript's structured error — and never
from numbers in a body. The guards feed ``af host collect --host claude``
the stream a spawned ``claude -p --output-format stream-json`` would print
(hand-written in the documented shape) and ``af host transcript`` a session
transcript.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import host_cli as hc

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
