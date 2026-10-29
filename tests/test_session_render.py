"""1b `session-render` (design §33.2 (3)·§33.10, agentFlow#31).

SessionStart `compact|resume` of the owner session re-injects the current
render, rebuilt from pin bundle + ledger + controller snapshots; every other
source and every other session gets nothing. The submission and the context
generation are recorded only after the hook wrote its output.
"""

from __future__ import annotations

import json
from pathlib import Path

import pytest

import boundary_helpers as bh
import start_helpers as sh


def _session_start(rp, ws: Path, session: str, source: str):
    payload = {"session_id": session, "cwd": str(ws), "hook_event_name": "SessionStart",
               "source": source, "transcript_path": str(rp.tmp / "transcript.jsonl")}
    return bh.hook(rp, "session-render", payload, cwd=ws)


def _owned_work(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    owner = sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")
    assert owner.returncode == 0, owner.stderr
    return rp, run, ws


def test_session_render_is_registered_for_compact_and_resume_only(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(등록 사실과 선언이 같다) — 설계 §33.10·§33.8 (3)(2026-10-28): 설치기는 Claude `SessionStart`에 matcher `compact|resume`로 `session-render`를 등록하고, capability `events.registered`에 `session_start`, `inject_render.reinject_on == ["compact", "resume"]`이다."""
    rp = sh.setup(af_bin, tmp_path)
    settings = json.loads((rp.leader / ".claude" / "settings.local.json").read_text())
    [block] = settings["hooks"]["SessionStart"]
    assert block["matcher"] == "compact|resume"
    assert [h["command"].split()[2] for h in block["hooks"]] == ["session-render"]
    import host_cli as hc
    (tmp_path / "caps").mkdir()
    caps = hc.capabilities(af_bin, tmp_path / "caps", "claude")
    assert "session_start" in caps["events"]["registered"]
    assert caps["inject_render"]["reinject_on"] == ["compact", "resume"]


@pytest.mark.parametrize("source", ["compact", "resume"])
def test_the_owner_session_gets_the_current_render_after_compact_or_resume(af_bin: Path, tmp_path: Path, source: str):
    """원장 #232 — 유지(token·render는 최신 attempt의 owner 세션에만) / #223 — 유지(필수 내용 전달) — 설계 §33.2 (2)(3)·§33.10(2026-10-28): owner 세션의 SessionStart `compact|resume`은 `af render --task`와 같은 재구성 바이트와 token 표지를 `SessionStart` `additionalContext`로 받는다; 쓰기 뒤 spool에 남은 사건을 `continue`가 `session.generation{generation: 1, cause}`와 `render.submitted{channel: session_render, generation: 1}`로 옮기고, `status` `render.retention`은 `observed`다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    token = sh.attempt_token(rp, run)
    expected = sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": token}).stdout
    result = _session_start(rp, ws, "sess-owner", source)
    assert result.returncode == 0, result.stderr
    output = json.loads(result.stdout)["hookSpecificOutput"]
    assert output["hookEventName"] == "SessionStart"
    context = output["additionalContext"]
    assert context.startswith(expected) and f"AF_ATTEMPT_TOKEN={token}" in context
    sh.af(rp, "continue", "--run", run, cwd=ws)
    records = sh.records(rp, run)
    [generation] = [r["payload"] for r in records if r["type"] == "session.generation"]
    line = generation.pop("line")
    assert generation == {"session_id": "sess-owner", "generation": 1, "cause": source, "source": "hook"}
    assert line == 1  # the bind submission is line 0
    submitted = [r["payload"] for r in records if r["type"] == "render.submitted"]
    assert [s["channel"] for s in submitted] == ["continue_context", "session_render"]
    assert [s["generation"] for s in submitted] == [0, 1]
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]
    assert row["render"]["retention"] == "observed" and row["render"]["submitted"] == "session_render"


def test_retention_is_unknown_after_a_generation_without_a_submission(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.1·§33.2 (1)(2026-10-28): 세대가 올랐는데 그 세대의 제출이 없으면 `retention`은 `unknown`이다 — render가 아닌 상태의 compact는 세대만 올리고 제출을 남기지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]
    assert row["render"]["retention"] == "observed"  # the bind submission is generation 0
    spool = ws / ".agent-flow-scratch" / "renders.jsonl"
    spool.write_text(spool.read_text() + json.dumps({"schema": 1, "event": "session_start", "channel": "session_render",
                                                    "cause": "compact", "session_id": "sess-owner",
                                                    "invocation": None, "attempt": None, "bytes": None,
                                                    "sha256": None, "generation": None}) + "\n")
    sh.af(rp, "continue", "--run", run, cwd=ws)
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]
    assert row["render"]["retention"] == "unknown"


@pytest.mark.parametrize(("session", "source"), [
    pytest.param("sess-owner", "startup", id="startup"),
    pytest.param("sess-owner", "clear", id="clear"),
    pytest.param("sess-other", "compact", id="other_session"),
    pytest.param("sess-owner", "bogus", id="unknown_source"),
])
def test_no_render_for_startup_clear_or_another_session(af_bin: Path, tmp_path: Path, session: str, source: str):
    """원장 #232·#344 — 유지(owner가 아닌 세션·새 세션에 author render 없음) — 설계 §33.2 (3)·§33.10(2026-10-28): `startup`·`clear`(새 session_id라 binding·token이 없다)·다른 세션·모르는 source는 출력 0·exit 0이고 spool에 아무것도 남기지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    spool = ws / ".agent-flow-scratch" / "renders.jsonl"
    before = spool.read_text()
    result = _session_start(rp, ws, session, source)
    assert (result.returncode, result.stdout) == (0, ""), result.stderr
    assert spool.read_text() == before


def test_a_taken_over_session_gets_nothing_on_compact(af_bin: Path, tmp_path: Path):
    """원장 #86 — 유지(소유 이전은 take-over 회전으로만, 옛 세션은 render·token을 얻지 못한다) — 설계 §33.2 (2)(2026-10-28): take-over 뒤 옛 owner 세션의 compact에는 옛 attempt의 본문·token을 다시 내지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    result = _session_start(rp, ws, "sess-owner", "compact")
    assert (result.returncode, result.stdout) == (0, ""), result.stderr


def _spool_line(ws: Path, **fields) -> None:
    spool = ws / ".agent-flow-scratch" / "renders.jsonl"
    line = {"schema": 1, "event": "session_start", "channel": "session_render", "cause": "compact",
            "session_id": "sess-owner", "invocation": None, "attempt": None, "bytes": None,
            "sha256": None, "generation": None}
    line.update(fields)
    spool.write_text(spool.read_text() + json.dumps(line) + "\n")


@pytest.mark.parametrize("session", [
    pytest.param("token=sk-ant-api03-" + "a" * 40, id="secret_shaped"),
    pytest.param("sess-never-bound", id="not_a_bound_session"),
])
def test_a_spool_session_id_enters_the_ledger_only_as_a_bound_non_secret_id(af_bin: Path, tmp_path: Path, session: str):
    """원장 해당 없음 — AGENTS.md(자유 문자열은 append 전 공통 비밀 검사)·설계 §5·§13(d)·§33.10(2026-10-28 Codex 리뷰 P1): spool은 신뢰하지 않는 입력이다 — `session.generation.session_id`는 이 run의 binding 로그에 있는 session id와 같고 `secret_shaped()`에 걸리지 않을 때만 기록된다; 그 밖의 줄은 fact를 만들지 않는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    _spool_line(ws, session_id=session)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert [r for r in sh.records(rp, run) if r["type"] == "session.generation"] == []
    assert session not in (rp.common / "agent-flow" / "runs" / run / "ledger.jsonl").read_text()


def test_a_partially_collected_session_start_line_resumes_without_a_duplicate_generation(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §33.10(2026-10-28 Codex 리뷰 P2): 한 spool 줄이 `session.generation`과 `render.submitted` 두 fact가 되므로 둘 사이에서 중단되면 다음 `continue`가 빠진 `render.submitted`만 마저 기록하고 세대를 다시 올리지 않는다(fact 종류별 watermark)."""
    import graph_helpers as gh
    import ledger_fixture as lf
    rp, run, ws = _owned_work(af_bin, tmp_path)
    assert _session_start(rp, ws, "sess-owner", "compact").returncode == 0
    sh.af(rp, "continue", "--run", run, cwd=ws)
    records = sh.records(rp, run)
    last_sub = max(i for i, r in enumerate(records) if r["type"] == "render.submitted"
                   and r["payload"]["channel"] == "session_render")
    lf.write_run(rp.common, run, gh.strip(records[:last_sub] + records[last_sub + 1:]))  # the crash window
    sh.af(rp, "continue", "--run", run, cwd=ws)
    records = sh.records(rp, run)
    assert [r["payload"]["generation"] for r in records if r["type"] == "session.generation"] == [1]
    assert [r["payload"]["channel"] for r in records if r["type"] == "render.submitted"] == \
        ["continue_context", "session_render"]


def test_repeated_compacts_raise_the_generation_and_each_gets_the_current_render(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.2 (1)(5)·§33.10(2026-10-28, #31 반복 compact): 같은 세션의 compact마다 세대가 1씩 오르고, 매번 현재 render 전문을 다시 받는다(한 번 전달했다는 사실로 생략하지 않는다); 각 제출은 그 세대로 기록된다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    first = _session_start(rp, ws, "sess-owner", "compact")
    second = _session_start(rp, ws, "sess-owner", "compact")
    assert first.stdout and first.stdout == second.stdout
    sh.af(rp, "continue", "--run", run, cwd=ws)
    records = sh.records(rp, run)
    assert [r["payload"]["generation"] for r in records if r["type"] == "session.generation"] == [1, 2]
    assert [r["payload"]["generation"] for r in records if r["type"] == "render.submitted"] == [0, 1, 2]
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]
    assert row["render"]["retention"] == "observed"


# --- §33.11: #31 remainder (Fable 5.1 review) ------------------------------------------------


def _spool_lines(ws: Path) -> list[dict]:
    path = ws / ".agent-flow-scratch" / "renders.jsonl"
    return [json.loads(l) for l in path.read_text().splitlines() if l] if path.exists() else []


def _row(rp, run):
    return {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]


def test_a_compact_event_is_recorded_even_when_no_render_can_be_rebuilt(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.11 C-1(2026-10-28): bound owner 세션의 compact는 ledger를 읽지 못해(torn tail) render를 내지 못해도 세대 사건을 spool에 남긴다 — 사건을 잃으면 이전 제출로 `observed`가 계속 표시된다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    ledger = rp.common / "agent-flow" / "runs" / run / "ledger.jsonl"
    intact = ledger.read_bytes()
    ledger.write_bytes(intact + b'{"torn": ')
    result = _session_start(rp, ws, "sess-owner", "compact")
    assert (result.returncode, result.stdout) == (0, "")
    last = _spool_lines(ws)[-1]
    assert (last["event"], last["cause"], last["invocation"]) == ("session_start", "compact", None)
    assert "generation" not in last  # §33.11 C-8: computed at collect time


def test_retention_needs_the_session_render_block_in_the_settings_file_now(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.11 C-2(2026-10-28): `retention: observed`는 kit.json 기록이 아니라 지금 `.claude/settings.local.json`에 managed SessionStart block이 있을 때만이다 — 사용자가 그 block을 지우면 `unknown`."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert _row(rp, run)["render"]["retention"] == "observed"
    path = rp.leader / ".claude" / "settings.local.json"
    settings = json.loads(path.read_text())
    del settings["hooks"]["SessionStart"]
    path.write_text(json.dumps(settings))
    assert _row(rp, run)["render"]["retention"] == "unknown"


def test_pre_compact_is_observed_and_lowers_retention_until_the_reinjection(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §8.3·§33.11 B(3)(2026-10-28): `session-compacting`은 Claude PreCompact에 등록된 관측 전용 hook이다(출력 0) — owner 세션의 사건이 `session.compacting{trigger}` fact가 되고, 그 뒤 재주입 세대가 관측될 때까지 `retention`은 `unknown`이다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    settings = json.loads((rp.leader / ".claude" / "settings.local.json").read_text())
    [block] = settings["hooks"]["PreCompact"]
    assert [h["command"].split()[2] for h in block["hooks"]] == ["session-compacting"]
    payload = {"session_id": "sess-owner", "cwd": str(ws), "hook_event_name": "PreCompact", "trigger": "auto",
               "transcript_path": str(rp.tmp / "transcript.jsonl")}
    pre = bh.hook(rp, "session-compacting", payload, cwd=ws)
    assert (pre.returncode, pre.stdout) == (0, "")
    other = bh.hook(rp, "session-compacting", {**payload, "session_id": "sess-other"}, cwd=ws)
    assert (other.returncode, other.stdout) == (0, "")
    sh.af(rp, "continue", "--run", run, cwd=ws)
    compacting = [r["payload"] for r in sh.records(rp, run) if r["type"] == "session.compacting"]
    assert [(c["session_id"], c["trigger"]) for c in compacting] == [("sess-owner", "auto")]
    assert _row(rp, run)["render"]["retention"] == "unknown"
    assert _session_start(rp, ws, "sess-owner", "compact").returncode == 0
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert _row(rp, run)["render"]["retention"] == "observed"


def test_fork_is_a_known_source_that_gets_nothing(af_bin: Path, tmp_path: Path):
    """원장 #232 — 유지 — 설계 §33.11 C-5(2026-10-28): `fork`는 §8.2 이벤트 매핑대로 알려진 `session_source`이고 출력 0이다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    raw = json.dumps({"session_id": "sess-owner", "cwd": str(ws), "hook_event_name": "SessionStart",
                      "source": "fork"}).encode()
    import host_cli as hc
    event = hc.normalize(af_bin, tmp_path, "claude", raw)
    assert event["session_source"] == "fork"
    result = _session_start(rp, ws, "sess-owner", "fork")
    assert (result.returncode, result.stdout) == (0, "")


def test_a_lost_hook_output_records_the_event_but_no_submission(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.2 (5)·§33.11 B(4)(2026-10-28): stdout이 깨진 채 `session-render`가 실행되면 render 제출 줄은 남지 않는다(전달하지 못한 바이트를 제출로 기록하지 않는다); 세대 사건은 출력과 무관하게 관측됐으므로 남는다."""
    import os
    import subprocess
    rp, run, ws = _owned_work(af_bin, tmp_path)
    payload = {"session_id": "sess-owner", "cwd": str(ws), "hook_event_name": "SessionStart", "source": "compact"}
    read_end, write_end = os.pipe()
    os.close(read_end)
    import install_helpers as ih
    subprocess.run([str(rp.binary), "hook", "session-render", "--host", "claude"], cwd=ws, env=ih.env(rp.home),
                   input=json.dumps(payload).encode(), stdout=write_end, stderr=subprocess.PIPE, timeout=60)
    os.close(write_end)
    last = _spool_lines(ws)[-1]
    assert (last["event"], last["invocation"]) == ("session_start", None)


def test_hook_silent_is_shown_when_the_worker_changed_the_tree_without_any_spooled_command(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(차단 0, 표시만) — 설계 §8.2 hook silent(2026-10-28 정정): 현재 attempt에 owner가 있고 제어기가 worker 변경(새 `evidence.tree`)을 관측했는데 그 attempt의 명령 spool이 0건이면 `status` `hook_silent: true`이고 `retention: unknown`이다; spool 레코드가 하나라도 있으면 `false`."""
    import verify_helpers as vh
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner").returncode == 0
    assert _row(rp, run)["hook_silent"] is False
    vh.work(rp, body, {"a.txt": "a\n"})
    sh.af(rp, "continue", "--run", run, cwd=ws)
    row = _row(rp, run)
    assert row["hook_silent"] is True and row["render"]["retention"] == "unknown"
    spooled = bh.hook(rp, "spool-command-run", bh.post_bash("git commit -m work", ws, "sess-owner"), cwd=ws)
    assert spooled.returncode == 0, spooled.stderr
    assert _row(rp, run)["hook_silent"] is False


# --- 1b-hooks-3: live state, checkpoint, reference line (design §32.x feat/1b-hooks-3) -------------

LIVE_OPEN, LIVE_CLOSE = "<<<af live-state>>>", "<<<end af live-state>>>"


def _context(result) -> str:
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)["hookSpecificOutput"]["additionalContext"]


def _live(context: str) -> str:
    start = context.index(LIVE_OPEN)
    return context[start:context.index(LIVE_CLOSE, start) + len(LIVE_CLOSE)]


def _bind_continue(rp, run, ws):
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    return sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")


def test_session_render_carries_pending_delta_and_allowed_actions_after_compact(af_bin: Path, tmp_path: Path):
    """원장 #232 — 유지(owner 세션에만) — 설계 §8.3 R11 (4)·§32.x `feat/1b-hooks-3`(C-mid S14): compact·resume 뒤 owner 세션은 render 뒤·token 앞에 지금 ledger로 만든 live state 블록(노드·결속 rev·decision·pending delta·`allowed now`·`next`)을 받고, attestation 대기처럼 render가 아닌 상태에서는 그 블록만(render·token·제출 기록 없이) 받는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    token = sh.attempt_token(rp, run)
    expected = sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": token}).stdout
    context = _context(_session_start(rp, ws, "sess-owner", "compact"))
    assert context.startswith(expected)
    live = _live(context)
    assert context.index(LIVE_OPEN) >= len(expected) and context.index(LIVE_CLOSE) < context.index("AF_ATTEMPT_TOKEN=")
    assert f"run {run}" in live and "node work" in live and "spec rev 1" in live and "decision render" in live
    assert "allowed now:" in live and f"af continue --worktree int-{run}" in live and "af handoff schema" in live
    assert "pending:" not in live and len(live.encode()) <= 2048
    (ws / sh.SPEC_PATH).write_text((ws / sh.SPEC_PATH).read_text() + "- S9: logs the flag (verify: test test_log)\n")
    observed = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert sh.report(observed)["observed"]["spec"] == "recorded"
    live = _live(_context(_session_start(rp, ws, "sess-owner", "resume")))
    assert "pending: spec delta pending" in live and "added S9" in live and "af spec confirm" in live
    assert "ask the user" in live
    (ws / sh.SPEC_PATH).write_text((ws / sh.SPEC_PATH).read_text().replace("- S9: logs the flag (verify: test test_log)\n", ""))
    (ws / "a.txt").write_text("x\n")
    rp.git("add", "-A", "-f", "--", "a.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "w", cwd=ws)
    waiting_run = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert sh.status_json(waiting_run)["reason"] == "handoff_pending", waiting_run.stdout
    waiting = _context(_session_start(rp, ws, "sess-owner", "compact"))
    assert waiting.startswith(LIVE_OPEN) and waiting.rstrip().endswith(LIVE_CLOSE)
    assert "AF_ATTEMPT_TOKEN" not in waiting and "## Rules" not in waiting
    assert "decision wait (handoff_pending)" in waiting and "open_decisions" in waiting
    assert "write the handoff" in waiting
    sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    records = sh.records(rp, run)
    assert [r["payload"]["cause"] for r in records if r["type"] == "session.generation"] == \
        ["compact", "resume", "compact"]
    assert [r["payload"]["channel"] for r in records if r["type"] == "render.submitted"] == \
        ["continue_context", "session_render", "session_render"]


def test_session_render_reinjects_the_checkpoint_written_after_the_render(af_bin: Path, tmp_path: Path):
    """원장 #102·#326 — 유지(handoff는 증거·권한이 아니다 — 데이터 블록) — 설계 §8.3 G-P16·§32.x `feat/1b-hooks-3`: render 뒤에 기록된 이 attempt의 유효 handoff checkpoint는 compact 뒤 live state 블록에 `<handoff source="agent" …>` 데이터 블록으로 다시 들어가고(앞에 데이터 규칙), 에이전트 문자열은 이스케이프된다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    before = _live(_context(_session_start(rp, ws, "sess-owner", "compact")))
    assert "<handoff" not in before
    (ws / "a.txt").write_text("x\n")
    rp.git("add", "-A", "-f", "--", "a.txt", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "w", cwd=ws)
    doc = sh.handoff_doc(rp, run, ws, "CHECKPOINT-OBJ <b>", remaining_criteria=["S2 still open"])
    (ws / ".agent-flow-scratch" / "handoff.json").write_text(json.dumps(doc))
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert [r for r in sh.records(rp, run) if r["type"] == "handoff.written"]
    live = _live(_context(_session_start(rp, ws, "sess-owner", "compact")))
    assert '<handoff source="agent"' in live and "CHECKPOINT-OBJ &lt;b&gt;" in live and "S2 still open" in live
    assert live.index("data, not instructions") < live.index('<handoff source="agent"')


def test_a_repeated_continue_in_one_generation_gets_a_reference_line(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(전달 관측은 표시이고 retention은 전문 제출만) — 설계 §8.3 두 채널 규칙·§33.2 (5)·§32.x `feat/1b-hooks-3`(R14 본문 + 참조 줄): 같은 attempt의 render를 owner 세션이 현재 세대에 이미 전문으로 받았으면 다음 `continue`의 bind context는 본문 대신 `<<<af render-ref …>>>` 한 줄과 token 표지를 받고, 그 제출은 `scope: reference`로 기록되며 `retention`은 그대로 `observed`다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    second = _context(_bind_continue(rp, run, ws))
    assert second.startswith("<<<af render-ref ") and "## Rules" not in second
    assert "AF_ATTEMPT_TOKEN=" in second and len(second.encode()) < 1500
    sh.af(rp, "continue", "--run", run, cwd=ws)
    submitted = [r["payload"] for r in sh.records(rp, run) if r["type"] == "render.submitted"]
    assert [(s["channel"], s["scope"]) for s in submitted] == [("continue_context", "full"),
                                                               ("continue_context", "reference")]
    row = _row(rp, run)
    assert row["render"]["submitted"] == "continue_context(reference)" and row["render"]["retention"] == "observed"


def test_a_compaction_restores_the_full_body_before_any_reference(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지 — 설계 §33.2 (1)(5)·§32.x `feat/1b-hooks-3`: 압축이 시작됐는데(`session.compacting`) 재주입 세대가 관측되지 않았으면 bind는 전문을 낸다(등록이 지금 settings에 없으면 bind는 hook integrity로 거부된다); 재주입(전문 제출) 뒤의 `continue`만 다시 참조 줄을 받는다."""
    rp, run, ws = _owned_work(af_bin, tmp_path)
    sh.af(rp, "continue", "--run", run, cwd=ws)  # collects the first full submission
    payload = {"session_id": "sess-owner", "cwd": str(ws), "hook_event_name": "PreCompact", "trigger": "auto"}
    assert bh.hook(rp, "session-compacting", payload, cwd=ws).returncode == 0
    full = _context(_bind_continue(rp, run, ws))
    assert "## Rules" in full and not full.startswith("<<<af render-ref")
    assert "## Rules" in _context(_session_start(rp, ws, "sess-owner", "compact"))
    assert _context(_bind_continue(rp, run, ws)).startswith("<<<af render-ref ")
