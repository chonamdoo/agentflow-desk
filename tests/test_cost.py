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

    Usage inside the half-open window ``[since, until)`` is summed once per message id (the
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
    # msg_3 sits exactly on `until`: the window is half-open, so it belongs
    # to the next attempt and is never counted twice.
    assert usage == {
        "kind": "host",
        "model_requested": None,
        "model_observed": "claude-opus-4-1",
        "input_tokens": 30,
        "cache_creation_input_tokens": 100,
        "cache_read_input_tokens": 3000,
        "output_tokens": 12,
        "usd": None,
        "status": "observed_from_transcript",
        "messages": 2,
    }
    assert out["dropped_lines"] == 1  # the torn last line
    assert out["too_large"] is False
    after = hc.transcript(af_bin, work, path, UNTIL, "2026-10-27T10:30:00.001Z")["usage"]
    assert (after["input_tokens"], after["messages"]) == (30, 1)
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


def test_window_boundaries_partition_messages_without_double_counting(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(인접 attempt 창 `[a, b)`·`[b, c)`의 합은 `[a, c)`와 같다 — 경계 시각 메시지 이중 계상 없음)."""
    stamps = ["2026-10-27T10:00:00Z", "2026-10-27T10:10:00Z", "2026-10-27T10:20:00Z", "2026-10-27T10:29:59.999Z"]
    entries = [_assistant(f"m{i}", ts, _usage(1, 0, 0, 1)) for i, ts in enumerate(stamps)]
    path = _write(tmp_path / "t.jsonl", entries)
    cuts = [SINCE, "2026-10-27T10:10:00Z", "2026-10-27T10:20:00Z", UNTIL]
    parts = [hc.transcript(af_bin, tmp_path, path, a, b)["usage"]["messages"] for a, b in zip(cuts, cuts[1:])]
    assert parts == [1, 1, 2]
    assert sum(parts) == hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)["usage"]["messages"] == 4

    # One message whose content blocks straddle a cut belongs to the window
    # of its first timestamp only: the split sums equal the whole window.
    straddle = [
        _assistant("x", "2026-10-27T10:09:59Z", _usage(7, 0, 0, 1), model="claude-opus-5-5"),
        _assistant("x", "2026-10-27T10:10:00Z", _usage(7, 0, 0, 3), model="claude-opus-5-5"),
    ]
    path = _write(tmp_path / "s.jsonl", straddle)
    left = hc.transcript(af_bin, tmp_path, path, SINCE, "2026-10-27T10:10:00Z")["usage"]
    right = hc.transcript(af_bin, tmp_path, path, "2026-10-27T10:10:00Z", UNTIL)["usage"]
    whole = hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)["usage"]
    assert (left["messages"], right["messages"], whole["messages"]) == (1, 0, 1)
    assert left["output_tokens"] == whole["output_tokens"] == 3  # the last occurrence's usage
    assert right["status"] == "unobserved" and right["usd"] is None
    assert left["usd"] == pytest.approx(whole["usd"])


def test_lone_surrogates_do_not_drop_transcript_usage(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(짝 없는 surrogate가 든 assistant 줄도 usage에 들어간다 — 버리면 과소 집계가 완전 관측처럼 보인다, 설계 §5 (vi))."""
    good = json.dumps(_assistant("a", "2026-10-27T10:01:00Z", _usage(1, 2, 3, 4)))
    odd = json.dumps(_assistant("b", "2026-10-27T10:02:00Z", _usage(10, 20, 30, 40), text="TEXT"))
    odd = odd.replace("TEXT", "x \\udc00 y")
    path = tmp_path / "t.jsonl"
    path.write_text(good + "\n" + odd + "\n", "utf-8")
    out = hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)
    assert out["dropped_lines"] == 0
    assert (out["usage"]["input_tokens"], out["usage"]["messages"]) == (11, 2)


PRICED = "claude-opus-5-5"


def test_priced_model_yields_positive_usd_through_the_cli(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(내장 정가표의 모델은 양수 USD로 환산된다; 5m/1h cache write 분리가 있으면 그것을, 없으면 5m 단가, 설계 §16.2 v2.10.3)."""
    with_split = _usage(1_000_000, 200_000, 1_000_000, 100_000)
    with_split["cache_creation"] = {"ephemeral_5m_input_tokens": 100_000, "ephemeral_1h_input_tokens": 100_000}
    path = _write(tmp_path / "a.jsonl", [_assistant("a", "2026-10-27T10:01:00Z", with_split, model=PRICED)])
    usage = hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)["usage"]
    # opus-5-5: input 4, output 20, cache_write_5m 5, cache_write_1h 8, cache_read 0.20 USD/MTok
    assert usage["usd"] == pytest.approx(4.0 + 2.0 + 0.5 + 0.8 + 0.2)
    assert usage["usd"] > 0

    no_split = _usage(0, 1_000_000, 0, 0)
    path = _write(tmp_path / "b.jsonl", [_assistant("b", "2026-10-27T10:01:00Z", no_split, model=PRICED)])
    assert hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)["usage"]["usd"] == pytest.approx(5.0)


@pytest.mark.parametrize(
    "models",
    (["claude-haiku-5-5"], ["claude-opus-4-1"], [PRICED, "claude-haiku-5-5"]),
    ids=("haiku-tiered", "unlisted", "mixed"),
)
def test_unpriced_model_is_null_usd_not_zero(af_bin: Path, tmp_path: Path, models):
    """원장 #260 — 유지(표에 없는 모델·구간 가격 모델이 하나라도 있으면 `usd: null` — 0이나 부분합이 아니다)."""
    entries = [_assistant(f"m{i}", "2026-10-27T10:01:00Z", _usage(10, 0, 0, 10), model=m) for i, m in enumerate(models)]
    usage = hc.transcript(af_bin, tmp_path, _write(tmp_path / "t.jsonl", entries), SINCE, UNTIL)["usage"]
    assert usage["usd"] is None
    assert usage["input_tokens"] == 10 * len(models)


def test_embedded_price_table_is_the_first_party_list_price(repo: Path):
    """원장 해당 없음 — 설계 §16.2 `pricing.json` 스키마 2(정확한 model id별 5단가 + G-P17 `retirement_date`(출처 없는 날짜는 null), 출처·as_of; 구간 가격 모델은 표에 없음)."""
    table = json.loads((repo / "assets" / "pricing.json").read_text("utf-8"))
    assert set(table) == {"version", "source", "as_of", "models"}
    assert table["version"] == 2
    assert table["source"] == "Anthropic first-party API list price"
    assert table["as_of"] == "2026-10-06"
    keys = ("input", "output", "cache_write_5m", "cache_write_1h", "cache_read")
    expected = {
        "claude-fable-5-1": (10, 50, 12.5, 20, 0.25),
        "claude-opus-5-5": (4, 20, 5, 8, 0.20),
        "claude-sonnet-5-5": (2, 10, 2.5, 4, 0.20),
    }
    assert table["models"] == {
        model: {**{f"{k}_usd_per_mtok": v for k, v in zip(keys, prices)}, "retirement_date": None}
        for model, prices in expected.items()
    }


def test_oversized_transcript_is_too_large_and_unobserved(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(상한을 넘는 transcript는 읽지 않고 `unobserved` + `too_large` — 잘라 읽은 과소 합을 관측값으로 내지 않는다)."""
    limit = hc.capabilities(af_bin, tmp_path, "claude")["limits"]["transcript_bytes"]
    path = _write(tmp_path / "t.jsonl", [_assistant("a", "2026-10-27T10:01:00Z", _usage(1, 1, 1, 1))])
    with path.open("r+b") as handle:
        handle.truncate(limit + 1)  # sparse tail: cheap, and never read
    out = hc.transcript(af_bin, tmp_path, path, SINCE, UNTIL)
    assert out["too_large"] is True
    _unobserved(out["usage"])


# --- the cost.call lifecycle in `continue` (design §16.2, §20.2 PR 11) -----------------------

import graph_helpers as gh  # noqa: E402
import ledger_fixture as lf  # noqa: E402

USAGE_FIELDS = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens", "usd")


def _host_call(attempt: int) -> dict:
    return lf.rec("cost.call", {"call_id": f"h{attempt}", "kind": "host", "model_requested": None,
                                "kit_version": "2.0.0-alpha.0", "status": "incomplete", "attempt": attempt},
                  task="t1", attempt=attempt)


def test_cost_call_is_prerecorded_before_spawn_and_null_when_unobserved(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(후속: provider 오류·미관측 usage를 0으로 집계하지 않는다 — `cost.call`은 attempt 시작 전 `incomplete`로 선기록되고, 끝난 attempt의 관측 불가 호출은 `unobserved`·usage `null`로 확정되며 0이 아니다; budget 입력 아님) — 설계 §16.2 생명주기."""
    repo = gh.repo(af_bin, tmp_path)
    run = gh.Run(af_bin, repo, 1, gh.at_work() + [_host_call(1), lf.task_failed("t1", 1, "crash")])
    before = len(run.records())
    assert run.decision() == {"decision": "render"}
    added = run.records()[before:]
    assert [r["type"] for r in added] == ["attempt.reserved", "cost.call", "cost.call", "render.emitted"]
    reserved, pre, confirmed = added[0], added[1], added[2]
    assert reserved["payload"]["cause"] == "retry" and reserved["payload"]["attempt"] == 2
    # The new attempt's call is pre-recorded right after the reservation, before anything it does.
    assert pre["payload"]["status"] == "incomplete" and pre["payload"]["attempt"] == 2
    assert pre["payload"]["kind"] == "host" and pre["payload"]["model_requested"] is None
    # The finished attempt's open call is confirmed unobserved: null, never zero.
    assert confirmed["payload"]["call_id"] == "h1" and confirmed["payload"]["status"] == "unobserved"
    assert all(confirmed["payload"][k] is None for k in USAGE_FIELDS)
    # Confirmations are not repeated.
    count = run.types().count("cost.call")
    run.decision()
    assert run.types().count("cost.call") == count
    # The run's end confirms the last attempt's call before `run.done`.
    run.add(gh.tree(lf.SHA_B), lf.edge_taken(run.active(), "exited", "verify", run.next_invocation()),
            gh.verify(lf.SHA_B))
    run.decision()
    run.add(gh.review(lf.SHA_B), gh.review(lf.SHA_B, reviewer="fixture-b"), gh.spec_met(lf.SHA_B),
            gh.integrity(lf.SHA_B))
    assert run.decision() == {"decision": "done"}
    calls = [r["payload"] for r in run.records() if r["type"] == "cost.call"]
    closed = {c["call_id"] for c in calls if c["status"] != "incomplete"}
    assert {c["call_id"] for c in calls if c["status"] == "incomplete"} <= closed
    last = [r["type"] for r in run.records()]
    assert last.index("run.done") > max(i for i, r in enumerate(run.records())
                                        if r["type"] == "cost.call" and r["payload"]["status"] == "unobserved")
    assert all(c[k] is None for c in calls if c["status"] == "unobserved" for k in USAGE_FIELDS)



def test_host_call_of_a_bound_attempt_is_observed_from_its_transcript(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지(미관측은 null, 관측 가능하면 transcript로 채운다) — 설계 §16.2 v2.10.14(PR 11 리뷰 M8·Codex 6): bind hook이 받은 host `transcript_path`가 그 attempt의 binding에 있으면 attempt 종료 시 `cost.call(kind=host)`를 창 `[attempt.reserved.ts, 확정 시각)`의 transcript usage로 `observed_from_transcript` 확정한다(읽기만·복사 없음); 경로가 없으면 `unobserved`·null."""
    import datetime
    import time
    import boundary_helpers as bh
    import start_helpers as sh
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    reserved = sh.of_type(rp, run, "attempt.reserved")[-1]
    at = datetime.datetime.fromisoformat(reserved["ts"].replace("Z", "+00:00")) + datetime.timedelta(milliseconds=1)
    stamp = at.strftime("%Y-%m-%dT%H:%M:%S.") + f"{at.microsecond // 1000:03d}Z"
    transcript = _write(tmp_path / "session.jsonl", [_assistant("msg_w", stamp, _usage(11, 22, 33, 44))])
    before = transcript.read_bytes()
    payload = bh.post_bash(f"af continue --run {run}", ws, "sess-cost", stdout=plain.stdout)
    payload["transcript_path"] = str(transcript)
    assert bh.hook(rp, "bind-host-worktree", payload, cwd=ws).returncode == 0
    time.sleep(1.1)  # ledger timestamps are whole seconds: the window [reserved, confirmed) must hold the entry
    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    calls = [r["payload"] for r in sh.of_type(rp, run, "cost.call")
             if r["payload"]["kind"] == "host" and r["payload"]["attempt"] == reserved["payload"]["attempt"]
             and r["payload"]["status"] != "incomplete"]
    assert len(calls) == 1, calls
    call = calls[0]
    assert call["status"] == "observed_from_transcript"
    assert call["model_observed"] == "claude-opus-4-1" and call["model_requested"] is None
    assert (call["input_tokens"], call["cache_creation_input_tokens"], call["cache_read_input_tokens"],
            call["output_tokens"]) == (11, 22, 33, 44)
    assert transcript.read_bytes() == before
    assert str(transcript).encode() not in sh.ledger_path(rp, run).read_bytes()


def test_a_take_over_confirms_a_transcript_cost_whose_usd_a_lossy_parser_misreads(af_bin: Path, tmp_path: Path):
    """원장 #260 — 유지 / INV-6 — 설계 §5 바이트 형식(2026-10-29 Stage P 실관측): take-over가 확정하는 host `cost.call.usd`가 정확 왕복이 아닌 파서에서 다른 값으로 읽히는 실수(`0.0010806000000000001`)여도 seal 직후 재검증을 통과해 기록되고, 그 값이 바이트 그대로 남는다 — 전에는 "sealed record is invalid: … not in canonical form"으로 take-over가 거부됐다."""
    import datetime
    import time
    import boundary_helpers as bh
    import start_helpers as sh
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    reserved = sh.of_type(rp, run, "attempt.reserved")[-1]
    at = datetime.datetime.fromisoformat(reserved["ts"].replace("Z", "+00:00")) + datetime.timedelta(milliseconds=1)
    stamp = at.strftime("%Y-%m-%dT%H:%M:%S.") + f"{at.microsecond // 1000:03d}Z"
    transcript = _write(tmp_path / "session.jsonl",
                        [_assistant("msg_w", stamp, _usage(11, 22, 33, 46), model="claude-opus-5-5")])
    payload = bh.post_bash(f"af continue --run {run}", ws, "sess-cost", stdout=plain.stdout)
    payload["transcript_path"] = str(transcript)
    assert bh.hook(rp, "bind-host-worktree", payload, cwd=ws).returncode == 0
    time.sleep(1.1)
    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    [call] = [r["payload"] for r in sh.of_type(rp, run, "cost.call")
              if r["payload"]["kind"] == "host" and r["payload"]["attempt"] == reserved["payload"]["attempt"]
              and r["payload"]["status"] != "incomplete"]
    assert call["status"] == "observed_from_transcript" and call["usd"] == 0.0010806000000000001
    assert b'"usd":0.0010806000000000001' in sh.ledger_path(rp, run).read_bytes()
