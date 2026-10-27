"""Host-session cost observation guards (design §16.2, product-gaps G-P11).

A stage-1 worker is the user's host session, which the controller does not
spawn. Its ``cost.call(kind=host)`` is filled by the adapter's
``collect_usage(transcript, window)``: the host transcript is only read,
assistant usage inside the attempt window is deduplicated by message id,
and anything unobserved is ``null`` — never ``0``. The guards drive
``af host transcript`` (read-only) with hand-written transcripts in the
documented Claude JSONL shape.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import host_cli as hc

SINCE = "2026-10-27T10:00:00Z"
UNTIL = "2026-10-27T10:30:00Z"
USAGE_KEYS = {
    "kind",
    "model_requested",
    "model_observed",
    "input_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
    "output_tokens",
    "usd",
    "status",
    "messages",
}


def _assistant(msg_id: str, ts: str, usage: dict | None, *, model: str = "claude-opus-4-1", text: str = "ok") -> dict:
    message = {
        "id": msg_id,
        "type": "message",
        "role": "assistant",
        "model": model,
        "content": [{"type": "text", "text": text}],
    }
    if usage is not None:
        message["usage"] = usage
    return {
        "type": "assistant",
        "sessionId": "s1",
        "cwd": "/work/repo",
        "uuid": f"u-{msg_id}-{ts}",
        "timestamp": ts,
        "requestId": f"req_{msg_id}",
        "message": message,
    }


def _usage(i: int, cc: int, cr: int, o: int | None) -> dict:
    out = {"input_tokens": i, "cache_creation_input_tokens": cc, "cache_read_input_tokens": cr}
    if o is not None:
        out["output_tokens"] = o
    return out


def _write(path: Path, entries: list, *, torn: str = "") -> Path:
    path.write_text("".join(json.dumps(e) + "\n" for e in entries) + torn, "utf-8")
    return path


def _unobserved(usage: dict) -> None:
    assert set(usage) == USAGE_KEYS
    assert usage["kind"] == "host"
    assert usage["status"] == "unobserved"
    for key in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens", "usd"):
        assert usage[key] is None, key
    assert usage["model_requested"] is None and usage["model_observed"] is None


def test_host_session_cost_is_observed_from_transcript_or_null_never_zero(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(미관측 usage는 0이 아니라 null; host 세션 비용은 transcript 관측으로 채운다, G-P11).

    Usage inside ``[since, until]`` is summed once per message id (the
    transcript repeats a message per content block), entries outside the
    window, API-error placeholders and torn lines are ignored, an unpriced
    model is ``usd: null``, and a missing transcript or empty window is
    ``unobserved`` with every amount ``null``.
    """
    work = tmp_path / "work"
    work.mkdir()
    entries = [
        {"type": "user", "timestamp": "2026-10-27T10:00:00.500Z", "message": {"role": "user", "content": "go"}},
        _assistant("msg_before", "2026-10-27T09:59:59.999Z", _usage(1000, 1000, 1000, 1000)),
        _assistant("msg_1", "2026-10-27T10:00:01.000Z", _usage(10, 100, 1000, 1)),
        _assistant("msg_1", "2026-10-27T10:00:02.000Z", _usage(10, 100, 1000, 5)),
        _assistant("msg_2", "2026-10-27T10:10:00Z", _usage(20, 0, 2000, 7)),
        {
            "type": "assistant",
            "isApiErrorMessage": True,
            "error": "rate_limit",
            "timestamp": "2026-10-27T10:11:00Z",
            "message": {
                "id": "synthetic-1",
                "model": "<synthetic>",
                "role": "assistant",
                "content": [{"type": "text", "text": "API Error: 429 rate limited"}],
                "usage": _usage(0, 0, 0, 0),
            },
        },
        _assistant("msg_3", "2026-10-27T10:30:00Z", _usage(30, 3, 3000, 9)),
        _assistant("msg_after", "2026-10-27T10:30:00.001Z", _usage(1000, 1000, 1000, 1000)),
    ]
    path = _write(tmp_path / "t.jsonl", entries, torn='{"type": "assistant", "timestamp": "2026-10-27T10:20')
    before = path.read_bytes()

    out = hc.transcript(af_bin, work, path, SINCE, UNTIL)
    usage = out["usage"]
    assert set(usage) == USAGE_KEYS
    assert usage == {
        "kind": "host",
        "model_requested": None,
        "model_observed": "claude-opus-4-1",
        "input_tokens": 60,
        "cache_creation_input_tokens": 103,
        "cache_read_input_tokens": 6000,
        "output_tokens": 21,
        "usd": None,
        "status": "observed_from_transcript",
        "messages": 3,
    }
    assert path.read_bytes() == before
    assert hc.tree(work) == []

    # One message without output tokens: the output sum is unknown, not short.
    missing_output = entries[:4] + [_assistant("msg_2", "2026-10-27T10:10:00Z", _usage(20, 0, 2000, None))]
    usage = hc.transcript(af_bin, work, _write(tmp_path / "m.jsonl", missing_output), SINCE, UNTIL)["usage"]
    assert usage["output_tokens"] is None
    assert usage["input_tokens"] == 30
    assert usage["status"] == "observed_from_transcript"

    # Nothing in the window, no file, a directory, an empty file: unobserved.
    _unobserved(hc.transcript(af_bin, work, path, "2026-10-28T00:00:00Z", "2026-10-28T01:00:00Z")["usage"])
    _unobserved(hc.transcript(af_bin, work, tmp_path / "absent.jsonl", SINCE, UNTIL)["usage"])
    _unobserved(hc.transcript(af_bin, work, tmp_path, SINCE, UNTIL)["usage"])
    _unobserved(hc.transcript(af_bin, work, _write(tmp_path / "e.jsonl", []), SINCE, UNTIL)["usage"])
    # A host without a usage source never invents one.
    _unobserved(hc.transcript(af_bin, work, path, SINCE, UNTIL, host="generic")["usage"])


def test_mixed_models_in_one_window_leave_model_observed_null(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(관측 모델이 하나로 정해지지 않으면 `model_observed: null`; 토큰 합은 관측대로)."""
    entries = [
        _assistant("a", "2026-10-27T10:01:00Z", _usage(1, 2, 3, 4), model="claude-opus-4-1"),
        _assistant("b", "2026-10-27T10:02:00Z", _usage(1, 2, 3, 4), model="claude-sonnet-4-5"),
    ]
    usage = hc.transcript(af_bin, tmp_path, _write(tmp_path / "t.jsonl", entries), SINCE, UNTIL)["usage"]
    assert usage["model_observed"] is None
    assert (usage["input_tokens"], usage["output_tokens"], usage["messages"]) == (2, 8, 2)


@pytest.mark.parametrize(
    "window",
    (
        ("2026-10-27 10:00:00", UNTIL),
        (SINCE, "yesterday"),
        (UNTIL, SINCE),
    ),
    ids=("space", "word", "reversed"),
)
def test_transcript_window_must_be_rfc3339_and_ordered(af_bin: Path, tmp_path: Path, window):
    """원장 해당 없음 — 설계 §16.2(귀속 창은 `worker.turn_started/ended` 시각; 창을 추측하지 않는다 — 잘못된 창은 rc 2)."""
    path = _write(tmp_path / "t.jsonl", [])
    result = hc.af(
        af_bin, tmp_path, "host", "transcript", "--host", "claude", "--transcript", str(path),
        "--since", window[0], "--until", window[1],
    )
    assert result.returncode == 2
    assert result.stdout == b""
