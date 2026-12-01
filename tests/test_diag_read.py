"""§37 diagnostics are readable through `af status` and never written by it (design §6 `status --diagnostics`,
§37.4 6, #238).

Output contract read here:

* a run row of ``af status`` carries ``hook_diagnostics`` for a run that has not ended and for the selected run:
  ``{store, events, hook_errors, last_hook_error{reason_code, ts, hook_name, event_seq}|null, lost_count,
  lost_count_unknown, corrupt_lines}`` — observation only;
* ``af status --diagnostics [--run <id>]`` prints one JSON line
  ``{"diagnostics": {schema, run, store, message, streams[{stream, events, hook_errors, last_hook_error, listed[]}]}}``;
* neither takes a lock, writes, or evicts anything under ``<git common dir>/agent-flow/diagnostics``.

Nothing here imports the implementation; the streams are written the way §37.4 lays them out.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import time
from pathlib import Path


import boundary_helpers as bh
import install_helpers as ih
import start_helpers as sh

TS = "2026-12-01T03:24:14.123456789Z"


def _event(seq: int, category: str, reason: str, hook: str = "bind-host-worktree", **extra) -> dict:
    return {"schema": 1, "event_seq": seq, "parent_seq": None, "parent_stream": None,
            "correlation_key": f"c{seq}", "hook_invocation_id": None, "ts": TS, "monotonic_ns": 1,
            "run_alias": None, "task": None, "attempt": None, "invocation": None, "host_session_id": "sess-secret",
            "session_generation": None, "hook_name": hook, "event_kind": "post_tool", "fact_kind": None,
            "spool_line": None, "verdict_category": category, "reason_code": reason,
            "runtime": {"outcome": "Allow", "exit_code": 0}, "ledger_read_state": "not_attempted",
            "metrics": {"lost_count_unknown": False}, **extra}


def _write_stream(rp: bh.Repo, stream: str, events: list[dict]) -> Path:
    root = rp.common / "agent-flow" / "diagnostics"
    path = root / ("unassociated.jsonl" if stream == "unassociated" else f"{stream}/events.jsonl")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(e, separators=(",", ":")) + "\n" for e in events), encoding="utf-8")
    meta = root / ".meta.json"
    known = json.loads(meta.read_text()) if meta.exists() else {
        "global_seq_floor": 0, "unsequenced_drops": 0, "timeout_drops_unknown": False, "total_bytes_cached": 0,
        "total_events_cached": 0, "last_drain_id": None, "streams": {}, "overflow_evicted_count": 0}
    known["streams"][stream] = {"next_seq": len(events) + 1, "evicted_min_seq": 0, "evicted_max_seq": 0,
                                "evicted_count": 0, "reentry_floor_seq": None, "prior_gap_unknown": False}
    meta.write_text(json.dumps(known, separators=(",", ":")), encoding="utf-8")
    return path


def _started(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    return rp, body["run"]


def _row(rp: bh.Repo, run: str, *args: str) -> dict:
    result = sh.af(rp, "status", *args)
    assert result.returncode == 0, result.stdout + result.stderr
    return {r["run"]: r for r in sh.report(result)["runs"]}[run]


def _diagnostics(rp: bh.Repo, *args: str) -> dict:
    result = sh.af(rp, "status", "--diagnostics", *args)
    assert result.returncode == 0, result.stdout + result.stderr
    assert result.stdout.count("\n") == 1, result.stdout
    return json.loads(result.stdout)["diagnostics"]


def _store(rp: bh.Repo) -> dict:
    return ih.tree_state(rp.common / "agent-flow" / "diagnostics")


def test_status_without_a_diagnostics_store_reports_none_and_creates_nothing(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(침묵은 성공이 아니다: 진단이 없다는 사실을 말한다) — 설계 §6 `status --diagnostics`·§37.4 6: 저장소가 없어도 rc 0·`store: absent`·`message: no diagnostics`이고 저장소 디렉터리를 만들지 않는다(읽기 전용); 행의 `hook_diagnostics`는 0건이다."""
    rp, run = _started(af_bin, tmp_path)
    root = rp.common / "agent-flow" / "diagnostics"
    shutil.rmtree(root, ignore_errors=True)
    assert not root.exists()
    shown = _diagnostics(rp, "--run", run)
    assert shown["store"] == "absent" and shown["message"] == "no diagnostics" and shown["run"] == run
    assert [s["stream"] for s in shown["streams"]] == [f"runs/{run}", "unassociated"]
    assert all(s["events"] == 0 and s["listed"] == [] for s in shown["streams"])
    row = _row(rp, run)["hook_diagnostics"]
    assert row["store"] == "absent" and row["events"] == 0 and row["hook_errors"] == 0
    assert row["last_hook_error"] is None
    assert not root.exists()


def test_status_row_names_the_hook_errors_of_the_run_and_the_latest_kind(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(관측은 표시일 뿐 gate가 아니다) / #203 — 유지(판정기 오류는 allow, 그래서 `status`에 보여야 한다) — 설계 §6 `status`·§37 5: run 행 `hook_diagnostics`는 그 run 스트림의 `hook_error` 건수와 마지막 사유 코드·시각·hook을 읽기만 해 보인다; `Decision`(`next_command`)은 진단 유무와 같다."""
    rp, run = _started(af_bin, tmp_path)
    before = _row(rp, run)
    events = [_event(1, "observed", "render_prepared"),
              _event(2, "hook_error", "world_load_failed"),
              _event(3, "normal_excluded", "subagent_call"),
              _event(4, "hook_error", "ledger_append_failed", hook="spool")]
    _write_stream(rp, f"runs/{run}", events)
    state = _store(rp)
    row = _row(rp, run)
    diag = row["hook_diagnostics"]
    assert diag["store"] == "present" and diag["events"] == 4 and diag["hook_errors"] == 2
    assert diag["last_hook_error"] == {"reason_code": "ledger_append_failed", "ts": TS, "hook_name": "spool",
                                       "event_seq": 4}
    assert diag["lost_count"] == 0 and diag["lost_count_unknown"] is False and diag["corrupt_lines"] == 0
    assert row["next_command"] == before["next_command"] and row["waiting_on"] == before["waiting_on"]
    assert _store(rp) == state, "status wrote into the diagnostics store"


def test_status_diagnostics_lists_the_events_read_only_without_session_ids(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §6 `status --diagnostics`·§37.4 4·5: 선택한 run 스트림과 미결속 스트림의 사건을 최신 50건까지 읽어 보인다 — 쓰기·락 파일 생성·퇴출 0(스냅숏 바이트 동일), host session id·argv는 싣지 않는다; 손상 줄은 `corrupt_lines`로 센다."""
    rp, run = _started(af_bin, tmp_path)
    events = [_event(i, "observed", "render_prepared") for i in range(1, 61)]
    events.append(_event(61, "hook_error", "invalid_payload_json", hook="bind-host-worktree"))
    path = _write_stream(rp, f"runs/{run}", events)
    path.write_text(path.read_text() + "{not json\n", encoding="utf-8")
    _write_stream(rp, "unassociated", [_event(1, "hook_error", "invalid_payload_json", hook="spool")])
    state = _store(rp)
    shown = _diagnostics(rp, "--run", run)
    assert shown["store"] == "present" and shown["message"] is None
    mine, unassociated = shown["streams"]
    assert mine["stream"] == f"runs/{run}" and mine["events"] == 61 and mine["hook_errors"] == 1
    assert mine["corrupt_lines"] == 1
    assert len(mine["listed"]) == 50 and mine["listed"][-1]["event_seq"] == 61 and mine["listed"][0]["event_seq"] == 12
    assert mine["listed"][-1] == {"event_seq": 61, "ts": TS, "hook_name": "bind-host-worktree",
                                  "event_kind": "post_tool", "verdict_category": "hook_error",
                                  "reason_code": "invalid_payload_json", "task": None, "attempt": None,
                                  "outcome": "Allow", "exit_code": 0}
    assert unassociated["stream"] == "unassociated" and unassociated["hook_errors"] == 1
    assert "sess-secret" not in json.dumps(shown)
    assert _store(rp) == state, "status --diagnostics wrote into the diagnostics store"


def test_status_diagnostics_is_a_flag_of_status_not_a_verb(af_bin: Path, tmp_path: Path):
    """원장 #222 — 유지(새 사전 차단·새 동사 없음) — 설계 §37.4 6: `af diag`라는 동사는 없고 `--diagnostics`는 `--all`·`--summary`·`--board`·`--watch`와 함께 쓸 수 없다(rc 2, 쓰기 0)."""
    rp, run = _started(af_bin, tmp_path)
    assert sh.af(rp, "diag", "show").returncode != 0
    for other in ("--all", "--summary", "--board", "--watch"):
        refused = sh.af(rp, "status", "--diagnostics", other)
        assert refused.returncode == 2, (other, refused.stdout, refused.stderr)
    assert sh.af(rp, "status", "--diagnostics", "--run", "not-a-run").returncode == 2


def test_a_malformed_hook_payload_shows_up_in_status_diagnostics(af_bin: Path, tmp_path: Path):
    """원장 #203 — 유지(hook 오류는 fail-open이고 exit 0·stdout 0) / #181 — 유지 — 설계 §37.2·§6 `status --diagnostics`: 잘못된 JSON 입력의 hook은 exit 0·stdout 0으로 끝나고, 분리 진단 writer가 쓴 `unassociated` 스트림의 `hook_error/invalid_payload_json`을 `status --diagnostics`가 읽어 보인다(실제 writer 경로 end-to-end)."""
    rp, run = _started(af_bin, tmp_path)
    result = subprocess.run([str(rp.binary), "hook", "bind-host-worktree", "--host", "claude"], cwd=rp.leader,
                            env=ih.env(rp.home), input=b"{not json", capture_output=True, timeout=60, check=False)
    assert result.returncode == 0 and result.stdout == b""
    deadline = time.monotonic() + 20
    found = None
    while time.monotonic() < deadline and not found:
        stream = _diagnostics(rp)["streams"][-1]
        found = [e for e in stream["listed"] if e["verdict_category"] == "hook_error"]
        if not found:
            time.sleep(0.2)
    assert found and found[-1]["reason_code"] == "invalid_payload_json", found
    assert stream["last_hook_error"]["reason_code"] == "invalid_payload_json"
