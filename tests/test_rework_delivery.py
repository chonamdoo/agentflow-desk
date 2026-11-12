"""Render delivery to the bound owner session (design §8.3 R11 (1)·§33.7, 2026-11-12 개정).

Stage 3b on arm (60 recorded sessions, read-only diagnosis 2026-11-12): after
a reviewer's ``request-changes`` the run went back to work, recorded the
rework render (the reviewers' findings and a new attempt token) and carried
the owner binding to the new attempt — but the builder session received the
render by one route only: the PostToolUse bind hook after a single, direct,
foreground, rc-0 ``af continue``. A wrapped call (``2>&1 | head``, ``cd …
&&``, an env prefix), a call the host moved to the background (a review
takes minutes; the host backgrounds a command after 120 s) or any other
command delivered nothing and said nothing, and every fallback (``af render
--task``, ``af review show``) needs the token only that hook hands out.
23 of 55 runs never received their first rework render (none finished);
51 of 55 never received their first work render (then ``stale_binding``).

Contract read here:

* the live owner session of the run's latest attempt (the binding log
  projection, INV-7) receives a render it has not been handed yet — the
  recorded render bytes and the attempt-token marker, as the bind hook's
  PostToolUse ``additionalContext`` — after its next tool call, whatever
  the call's shape or tool, once per render (the ``renders.jsonl`` line);
  its own lifecycle call gets what a direct one gets, whatever its shape;
* no other session (unbound, another session, a taken-over owner) and no
  subagent call of the owner receives the render or the token, and none of
  them uses up the owner's delivery (#232);
* in that state ``af render --task``, ``af review show``, the rework line of
  ``continue`` and the stop-gate name a command that works.

Real runs on an installed leader with fixture reviewers (``review_helpers``);
hook payloads are Claude Code shapes (``boundary_helpers``). Model calls: 0.
"""

from __future__ import annotations

import hashlib
import hmac
import json
from pathlib import Path

import pytest

import boundary_helpers as bh
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

OWNER = "sess-owner"
OTHER = "sess-other"
FINDING = "must-fix: the flag is never read by `main`"
REQUEST_CHANGES = {"*": {"stdout": f"{FINDING}\n\nverdict: request-changes\n"}}
REASONS = "## Rework reasons"


def _post(rp: bh.Repo, ws: Path, command: str, session: str = OWNER, *, stdout: str = "",
          response: dict | None = None, agent_id: str | None = None):
    """The bind hook on a Bash PostToolUse (``response`` replaces the tool response)."""
    payload = bh.post_bash(command, ws, session, stdout=stdout, agent_id=agent_id)
    if response is not None:
        payload["tool_response"] = response
    return bh.hook(rp, "bind-host-worktree", payload, cwd=ws)


def _post_read(rp: bh.Repo, ws: Path, path: Path, session: str = OWNER):
    """The bind hook on a Read PostToolUse (Claude Code shape)."""
    payload = {"hook_event_name": "PostToolUse", "tool_name": "Read", "session_id": session,
               "cwd": str(ws), "tool_use_id": "toolu_9", "tool_input": {"file_path": str(path)},
               "tool_response": {"type": "text", "file": {"filePath": str(path), "content": "x\n",
                                                          "numLines": 1, "startLine": 1, "totalLines": 1}}}
    return bh.hook(rp, "bind-host-worktree", payload, cwd=ws)


def _context(result) -> str:
    """The ``additionalContext`` the hook handed the session ('' for none)."""
    assert result.returncode == 0, (result.stdout, result.stderr)
    if not result.stdout:
        return ""
    return json.loads(result.stdout)["hookSpecificOutput"]["additionalContext"]


def _token(rp: bh.Repo, run: str, attempt: int, task: str = "t1") -> str:
    """The attempt token of ``attempt`` (design §4.2: HMAC(run secret, canonical[task, attempt, nonce]))."""
    reserved = [r["payload"] for r in sh.of_type(rp, run, "attempt.reserved")
                if r["payload"]["task"] == task and r["payload"]["attempt"] == attempt][-1]
    secret = (lf.run_dir(rp.common, run) / "secret").read_bytes()
    message = lf.canonical([task, attempt, reserved["nonce"]])
    return hmac.new(secret, message, hashlib.sha256).hexdigest()


def _spool(ws: Path) -> str:
    path = ws / ".agent-flow-scratch" / "renders.jsonl"
    return path.read_text() if path.exists() else ""


def _stop(rp: bh.Repo, ws: Path, session: str, *, active: bool = False):
    payload = {"hook_event_name": "Stop", "session_id": session, "cwd": str(ws), "stop_hook_active": active}
    return bh.hook(rp, "stop-gate", payload, cwd=ws)


def _bound_at_work(af_bin: Path, tmp_path: Path):
    """A real run at its work node whose owner session bound with a direct `continue` (attempt 1)."""
    rp, body, _ = rh.setup(af_bin, tmp_path)
    run, ws = body["run"], sh.ws_of(body)
    first = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    bound = _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=first.stdout))
    assert f"AF_ATTEMPT_TOKEN={_token(rp, run, 1)}" in bound  # the work render of attempt 1 arrived
    return rp, body, run, ws


def _request_changes(rp: bh.Repo, body: dict, tmp_path: Path):
    """`continue` verifies the worker's commit and runs the reviewers, who request changes."""
    rh.config(tmp_path, REQUEST_CHANGES)
    result = vh.cont(rp, body)
    assert rh.decision(result) == {"decision": "render"}, result.stdout + result.stderr
    run = body["run"]
    assert [r["payload"]["attempt"] for r in sh.of_type(rp, run, "attempt.reserved")] == [1, 2]
    # The controller carried the owner to the new attempt (INV-7): the session is bound.
    assert [b["session_id"] for b in bh.bindings(rp) if b["attempt"] == 2] == [OWNER]
    return result


def _rework_pending(af_bin: Path, tmp_path: Path):
    """The owner bound at work; the rework render of attempt 2 is recorded and not yet handed over."""
    rp, body, run, ws = _bound_at_work(af_bin, tmp_path)
    vh.work(rp, body, {"flag.txt": "x\n"})
    review = _request_changes(rp, body, tmp_path)
    return rp, body, run, ws, review


def _is_rework_render(rp: bh.Repo, run: str, ws: Path, context: str) -> None:
    """The context is the current rework render with the attempt-2 token, and that token works."""
    token = _token(rp, run, 2)
    rendered = sh.af(rp, "render", "--task", "t1", cwd=ws, extra_env={"AF_ATTEMPT_TOKEN": token})
    assert rendered.returncode == 0 and REASONS in rendered.stdout, rendered.stderr
    assert context.startswith(rendered.stdout), context[:400]
    assert FINDING in context and f"AF_ATTEMPT_TOKEN={token}" in context
    shown = sh.af(rp, "review", "show", cwd=ws, extra_env={"AF_ATTEMPT_TOKEN": token})
    assert FINDING in shown.stdout, shown.stderr


WRAPPED = {
    "pipe": "af continue --worktree {ws} 2>&1 | head -40",
    "redirect": "af continue --worktree {ws} 2>&1",
    "cd_prefix": "cd {path} && af continue --worktree {ws}",
    "env_prefix": "AF_ATTEMPT_TOKEN=stale af continue --worktree {ws}",
    "status_pipe": "af status --worktree {ws} | head -5",
}


@pytest.mark.parametrize("shape", list(WRAPPED))
def test_the_owner_receives_the_rework_render_after_a_wrapped_lifecycle_call(af_bin: Path, tmp_path: Path,
                                                                             shape: str):
    """원장 #291 — 유지(결속은 감싸지 않은 단일 직접 호출의 출력에서만 만든다 — 여기서는 새 결속이 없다) / #232 — 유지(render·token은 최신 attempt의 owner 세션에만) — 설계 §8.3 R11 (1)·§33.7(2026-11-12 개정, Stage 3b 진단: 감싼 `af continue` 뒤 rework render 미도착 23/55): 리뷰가 `request-changes`를 내 rework render(attempt 2)가 기록된 뒤, 결속된 owner 세션이 `af continue`를 파이프·`2>&1`·`cd … &&`·앞쪽 변수 대입으로 감싸거나 `af status`를 감싸 실행해도 그 PostToolUse 뒤에 `af render --task`와 같은 render 바이트(리뷰 지적 포함)와 attempt 2 token 표지를 받고, 그 token으로 `af review show`가 지적 전문을 낸다; 감싼 lifecycle 호출은 직접 호출과 같은 것을 다시 받고(token 표지), 무관한 다음 호출에는 이미 넘어간 render가 다시 나가지 않는다."""
    rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
    command = WRAPPED[shape].format(ws=f"int-{run}", path=ws)
    output = review.stdout
    if shape == "status_pipe":
        output = sh.af(rp, "status", "--worktree", f"int-{run}", cwd=ws).stdout
    before = _spool(ws)
    _is_rework_render(rp, run, ws, _context(_post(rp, ws, command, stdout=output)))
    assert len(_spool(ws).splitlines()) == len(before.splitlines()) + 1  # one submission recorded
    # The same call again gets what a direct call gets; any other call nothing more.
    assert f"AF_ATTEMPT_TOKEN={_token(rp, run, 2)}" in _context(_post(rp, ws, command, stdout=output))
    assert _context(_post(rp, ws, "git status --short")) == ""


@pytest.mark.parametrize("later", ["bash", "read"])
def test_a_backgrounded_review_call_is_followed_by_the_render_at_the_next_tool_call(af_bin: Path, tmp_path: Path,
                                                                                   later: str):
    """원장 #232 — 유지 / #39 결(서브에이전트는 귀속을 바꾸지 않는다, INV-7(iii)) — 설계 §8.3 R11 (1)·§33.7(2026-11-12 개정, Stage 3b 진단: 리뷰를 돌린 `af continue` 41/55가 120 s 뒤 백그라운드로 옮겨져 그 호출의 hook에 출력이 없었다): host가 백그라운드로 옮긴 `af continue`의 PostToolUse(출력 없음)에는 넘길 것이 없고, 그 프로세스가 끝나 rework render가 기록된 뒤 owner 세션의 다음 도구 호출 — 무관한 Bash 명령이든 Read든 — 뒤에 render와 attempt 2 token이 넘어간다; 그 사이 owner 세션 서브에이전트(`agent_id`)의 호출은 render를 받지도 써 버리지도 않는다."""
    rp, body, run, ws = _bound_at_work(af_bin, tmp_path)
    vh.work(rp, body, {"flag.txt": "x\n"})
    moved = {"stdout": "", "stderr": "", "interrupted": False, "isImage": False,
             "backgroundTaskId": "bash_7", "timedOutAfterMs": 120000}
    assert _context(_post(rp, ws, f"af continue --worktree int-{run}", response=moved)) == ""
    _request_changes(rp, body, tmp_path)  # the backgrounded process ends: verify, reviews, rework render
    assert _context(_post(rp, ws, "git log --oneline -1", agent_id="agent-1")) == ""
    if later == "bash":
        context = _context(_post(rp, ws, "git status --short"))
    else:
        context = _context(_post_read(rp, ws, ws / "flag.txt"))
    _is_rework_render(rp, run, ws, context)
    assert _context(_post(rp, ws, "git status --short")) == ""


@pytest.mark.parametrize("shape", ["pipe", "status_pipe"])
def test_a_subagents_wrapped_lifecycle_call_neither_receives_nor_uses_up_the_owners_render(af_bin: Path,
                                                                                         tmp_path: Path,
                                                                                         shape: str):
    """원장 #232 — 유지(render·token은 최신 attempt의 owner 세션에만) / #39 결(서브에이전트는 귀속을 바꾸지 않는다, INV-7(iii)) — 설계 §33.7(2026-11-12 개정, 서브에이전트 규칙은 두 전달 경로 모두): rework render(attempt 2)가 owner에게 아직 넘어가지 않은 상태에서 owner 세션의 서브에이전트(owner의 `session_id` + `agent_id`)가 `af continue`를 파이프로 감싸거나 `af status`를 감싸 실행해도 그 PostToolUse에는 render·리뷰 지적·attempt 2 token이 없고 spool에 제출이 남지 않는다 — 서브에이전트의 컨텍스트는 owner와 따로라 그 호출에 넘긴 render는 owner에게 닿지 않는다; 그 뒤 owner 세션(`agent_id` 없음)의 다음 도구 호출 뒤에 render와 attempt 2 token이 넘어간다."""
    rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
    command = WRAPPED[shape].format(ws=f"int-{run}", path=ws)
    output = review.stdout
    if shape == "status_pipe":
        output = sh.af(rp, "status", "--worktree", f"int-{run}", cwd=ws).stdout
    secret_bits = (_token(rp, run, 2), REASONS, FINDING)
    before = _spool(ws)
    result = _post(rp, ws, command, stdout=output, agent_id="agent-1")
    assert not any(bit in result.stdout + result.stderr for bit in secret_bits), result.stdout[:400]
    assert (result.returncode, result.stdout) == (0, ""), (result.stdout, result.stderr)
    assert _spool(ws) == before  # nothing recorded as handed to the owner session
    _is_rework_render(rp, run, ws, _context(_post(rp, ws, "git status --short")))


@pytest.mark.parametrize("render", ["rework", "first_work"])
def test_a_subagents_direct_continue_neither_receives_nor_uses_up_the_owners_render(af_bin: Path, tmp_path: Path,
                                                                                     render: str):
    """원장 #232 — 유지(render·token은 최신 attempt의 owner 세션에만) / #39 결(서브에이전트는 귀속을 바꾸지 않는다, INV-7(iii)) / multi r1 T12 — 유지(서브에이전트 호출도 binding은 부모 세션 하나) — 설계 §33.7(2026-11-12 개정, 서브에이전트 규칙은 직접 호출 경로에도): owner 세션의 서브에이전트(owner의 `session_id` + `agent_id`)가 감싸지 않은 단일 `af continue`를 실행해도 — 리뷰가 `request-changes`를 내 owner가 결속된 채 기록된 rework render(attempt 2)든, 아직 결속 전이라 그 호출이 부모 세션의 binding을 만드는 첫 work render(attempt 1)든 — 그 PostToolUse는 rc 0·출력 0이고 render·지적·token이 없으며 spool에 제출이 남지 않고, 그 attempt의 binding은 부모 세션 하나다; 그 뒤 owner 세션(`agent_id` 없음)의 다음 도구 호출 뒤에 그 render 전체와 그 attempt의 token이 넘어간다."""
    if render == "rework":
        rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
        attempt, output = 2, review.stdout
    else:
        rp, body, _ = rh.setup(af_bin, tmp_path)
        run, ws = body["run"], sh.ws_of(body)
        attempt, output = 1, sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws).stdout
    token = _token(rp, run, attempt)
    before = _spool(ws)
    result = _post(rp, ws, f"af continue --worktree int-{run}", stdout=output, agent_id="agent-1")
    leaked = (token, "AF_ATTEMPT_TOKEN=", "# agentFlow · node", FINDING)
    assert not any(bit in result.stdout + result.stderr for bit in leaked), result.stdout[:400]
    assert (result.returncode, result.stdout) == (0, ""), (result.stdout, result.stderr)
    assert _spool(ws) == before  # nothing recorded as handed to the owner session
    assert [b["session_id"] for b in bh.bindings(rp) if b["attempt"] == attempt] == [OWNER]
    context = _context(_post(rp, ws, "git status --short"))
    if render == "rework":
        _is_rework_render(rp, run, ws, context)
    else:
        rendered = sh.af(rp, "render", "--task", "t1", cwd=ws, extra_env={"AF_ATTEMPT_TOKEN": token})
        assert rendered.returncode == 0 and "· node work (" in rendered.stdout, rendered.stderr
        assert context.startswith(rendered.stdout) and f"AF_ATTEMPT_TOKEN={token}" in context, context[:400]


def test_render_and_review_show_name_what_works_and_the_rework_line_points_to_no_refused_command(
        af_bin: Path, tmp_path: Path):
    """원장 #232 — 유지(token 없는 `af render --task`·`af review show`는 빈 stdout·rc 0) / #291 — 유지(조용한 막힘 0: 출력이 다음 행동을 말한다) — 설계 §8.3·§33.7(2026-11-12 개정, Stage 3b 진단: rework 줄이 그 시점에 반드시 거절되는 `af render --task t1`을 가리켰고, `af review show`는 이유 없이 빈 출력이었다): rework 뒤 render가 아직 넘어가지 않은 상태에서 `continue`의 rework 줄은 token 없이 거절될 명령을 맨몸으로 가리키지 않고 `af continue --worktree <int>`를 이름 붙이며, token 없는 `af render --task t1`·`af review show`는 stdout 0·rc 0 그대로 stderr에 같은 명령을 이름 붙인다; owner 세션의 그 호출 뒤에는 render와 token이 넘어간다."""
    rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
    [line] = [l for l in review.stderr.splitlines() if l.startswith("rework: ")]
    assert line.startswith("rework: 2 reviewer(s) requested changes, 0 gate(s) failed — "), line
    assert f"af continue --worktree int-{run}" in line, line
    assert "(af render --task t1)" not in line and ("af render" not in line or "AF_ATTEMPT_TOKEN" in line), line
    for args in (("render", "--task", "t1"), ("review", "show")):
        result = sh.af(rp, *args, cwd=ws)
        assert (result.returncode, result.stdout) == (0, ""), result.stdout
        assert f"af continue --worktree int-{run}" in result.stderr, (args, result.stderr)
    withheld = sh.af(rp, "render", "--task", "t1", cwd=ws)
    assert withheld.stderr.startswith("render withheld: a current attempt token is required"), withheld.stderr
    _is_rework_render(rp, run, ws, _context(_post(rp, ws, "af render --task t1", stdout="")))
    assert _context(_post(rp, ws, "af review show", stdout="")) == ""


def test_no_other_session_receives_or_uses_up_the_owners_pending_render(af_bin: Path, tmp_path: Path):
    """원장 #232·#344 — 유지(owner가 아닌 세션·옛 owner에 author render·token 없음) / #86 — 유지(소유 이전은 take-over 회전으로만) — 설계 §8.3·§33.2 (2)·§33.7(2026-11-12 개정): rework render가 owner에게 아직 넘어가지 않은 상태에서 다른 세션이 감싼·직접 `af continue`, 무관한 명령, `af render --task`, `af review show`를 실행하거나 Stop해도 render·reviewer 지적·token을 받지 못하고, `af render --task`·`af review show`는 token 없이·옛 attempt token으로 빈 stdout이며, spool에 제출이 남지 않는다; owner는 그 뒤에도 render를 받는다. take-over 뒤 옛 owner의 호출에는 새 attempt의 token이 없다."""
    rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
    secret_bits = (_token(rp, run, 2), REASONS, FINDING)
    before = _spool(ws)
    calls = [(f"af continue --worktree int-{run} 2>&1 | head -40", review.stdout),
             (f"af continue --worktree int-{run}", review.stdout),
             ("git status --short", ""), ("af render --task t1", ""), ("af review show", "")]
    for command, output in calls:
        result = _post(rp, ws, command, OTHER, stdout=output)
        assert not any(bit in result.stdout + result.stderr for bit in secret_bits), command
    stop = _stop(rp, ws, OTHER)
    assert (stop.returncode, stop.stdout) == (0, ""), stop.stdout
    for args in (("render", "--task", "t1"), ("review", "show")):
        for presented in (None, _token(rp, run, 1)):
            extra = None if presented is None else {"AF_ATTEMPT_TOKEN": presented}
            result = sh.af(rp, *args, cwd=ws, extra_env=extra)
            assert result.stdout == "" and FINDING not in result.stderr, (args, result.stdout)
    assert _spool(ws) == before
    _is_rework_render(rp, run, ws, _context(_post(rp, ws, "git status --short")))

    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    newest = sh.of_type(rp, run, "attempt.reserved")[-1]["payload"]["attempt"]
    assert newest == 3
    for command, output in ((f"af continue --worktree int-{run} 2>&1 | head -40", take.stdout),
                            ("git status --short", "")):
        result = _post(rp, ws, command, OWNER, stdout=output)
        assert _token(rp, run, 3) not in result.stdout + result.stderr, command


def test_the_stop_gate_names_the_render_that_has_not_reached_the_session(af_bin: Path, tmp_path: Path):
    """원장 #228 — 유지(Stop hook은 읽기 전용·한 연쇄 1회 막기) — 설계 §32.x `feat/1b-hooks-3` 판정표·§33.7(2026-11-12 개정, Stage 3b 진단: render를 받지 못한 세션 23개 중 21개가 Stop 문장을 받았지만 그 문장은 지적이 어디 있는지도, 무엇이 render를 넘기는지도 말하지 않았다): owner 세션에 아직 넘어가지 않은 rework render가 있으면 Stop의 막기·알림 문장은 render가 이 세션에 닿지 않았다는 것과 `af continue --worktree <int>`(어떤 모양이든 그 뒤 hook이 render와 token을 넘긴다)를 이름 붙인다; render가 넘어간 뒤에는 원래의 work 단계 문장이다. 쓰기 0."""
    rp, body, run, ws, review = _rework_pending(af_bin, tmp_path)
    spool = _spool(ws)
    reason = json.loads(_stop(rp, ws, OWNER).stdout)["reason"]
    assert "has not reached this session" in reason and f"af continue --worktree int-{run}" in reason, reason
    assert "Rework reasons" in reason, reason
    note = json.loads(_stop(rp, ws, OWNER, active=True).stdout)["systemMessage"]
    assert "has not reached this session" in note and f"af continue --worktree int-{run}" in note, note
    assert _spool(ws) == spool
    _is_rework_render(rp, run, ws, _context(_post(rp, ws, f"af continue --worktree int-{run} | tail -3",
                                                 stdout=review.stdout)))
    reason = json.loads(_stop(rp, ws, OWNER).stdout)["reason"]
    assert "has not reached this session" not in reason and "commit it, write the handoff" in reason, reason


def test_the_first_work_render_reaches_a_session_bound_at_the_plan_step_through_wrapped_calls(
        af_bin: Path, tmp_path: Path):
    """원장 #291 — 유지 / #232 — 유지 — 설계 §8.3 R11 (1)·§8.3 G-P16(handoff 결속은 render가 넘긴 invocation·attempt)·§33.7(2026-11-12 개정, Stage 3b 진단: 첫 work render 미도착 51/55 → 그 51개 모두 첫 handoff `stale_binding`): 첫 직접 `af continue`로 결속한 세션(plan render 수신)이 `af plan submit` 뒤 `af continue`를 감싸 실행해 work render(i3)가 기록되면, 그 PostToolUse 뒤에 그 render 바이트와 attempt token을 받는다 — handoff가 결속할 invocation이 그 render에 있다."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    first = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    plan = _context(_post(rp, ws, f"af continue --worktree int-{run}", stdout=first.stdout))
    assert "af plan submit" in plan and [b["session_id"] for b in bh.bindings(rp)] == [OWNER]
    submitted = sh.submit_plan(rp, run, cwd=ws)
    assert submitted.returncode == 0, submitted.stderr
    assert _context(_post(rp, ws, f"af plan submit plan.json --run {run}", stdout=submitted.stdout)) == ""
    work = sh.af(rp, "continue", "--worktree", f"int-{run}", cwd=ws)
    assert sh.report(work)["decision"] == {"decision": "render"}, work.stdout
    context = _context(_post(rp, ws, f"cd {ws} && af continue --worktree int-{run} 2>&1 | tail -3",
                             stdout=work.stdout))
    token = _token(rp, run, 1)
    rendered = sh.af(rp, "render", "--task", "t1", cwd=ws, extra_env={"AF_ATTEMPT_TOKEN": token})
    assert "· node work (" in rendered.stdout and context.startswith(rendered.stdout), context[:400]
    assert f"AF_ATTEMPT_TOKEN={token}" in context
    invocation = sh.handoff_binding(rp, run, ws)["invocation"]
    assert f"invocation {invocation} ·" in context
