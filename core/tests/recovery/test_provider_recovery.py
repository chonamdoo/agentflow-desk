"""Provider outage recovery guards (design §6 해소 표 `provider_unavailable`, §14.1 G-P1 행, §32.x PR 15).

A started run on an installed leader whose two reviewer providers are
fixture executables (``review_helpers``) under the Landlock reviewer
profile. The Claude fixture prints Claude's ``--output-format json`` result
envelope; an outage is the envelope with ``is_error: true`` and the
structured ``error_status``/``error`` fields (design §5 (i)–(ii)) and exit 1.
The team pin (``.agent-flow/team.yaml`` ``policy_envelope.provider_retry``)
sets the backoff the run pins.

The generation property drives ``af replay`` over fixture ledgers and
compares its final Decision with an oracle written here from §5·§6·§32.2 (6).

Output contract read here: ``continue`` prints ``{run, decision, appended,
observed{review: ran|backoff|…, retry_at?}}``; ledger records
``provider.error{call_id, kind, category, retry_after_s, request_id,
observed_from, observed_at}``, ``cost.call``, ``evidence.review``,
``attempt.reserved``. Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import random
from pathlib import Path

import graph_helpers as gh
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

OVERLOADED = {"stdout": "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}",
              "exit": 1, "envelope": {"is_error": True, "error_status": 529, "error": "overloaded_error"}}
MODEL = "claude-opus-4-5"
REVIEWERS = ("execution:\n  reviewers:\n    - candidates:\n"
             f"        - {{provider: claude, model: {MODEL}}}\n"
             "        - {provider: codex}\n")


def _setup(af_bin: Path, tmp_path: Path, backoff: list[int]):
    team = f"schema: 1\npolicy_envelope:\n  provider_retry: {{max: 3, backoff_s: {json.dumps(backoff)}}}\n"
    return rh.setup(af_bin, tmp_path, profile=rh.profile_yaml(reviewers=REVIEWERS),
                    extra_files={".agent-flow/team.yaml": team})


def _errors(rp, body) -> list[dict]:
    return [r["payload"] for r in vh.of_type(rp, body, "provider.error")]


def test_fixture_provider_529_twice_then_done_on_attempt_1(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §20.2 1a 종료 조건 (8)·§14.1 G-P1·§32.x PR 15: fixture reviewer(Claude)가 두 job 연속 529(`overloaded`)를 내면 각 `continue`가 `provider.error{kind: reviewer}`를 남기고 `blocked(provider_unavailable{overloaded, exhausted: false})` exit 2(그 slot의 `evidence.review` 없음, attempt·round 비소비) — 셋째 `continue`가 backoff 뒤 재spawn해 두 승인으로 `done`; `provider.error` 정확히 2건, `attempt.reserved` 1건(attempt 1), 마지막 Claude `cost.call`의 `model_requested == model_observed`, `replay` `reproduced`."""
    rp, body, _ = _setup(af_bin, tmp_path, [0])
    # The fixture table is a file the next launch reads (`rh.config`), so each
    # table is set just before the jobs it is for.
    outage = rh.config(tmp_path, {"claude": {**OVERLOADED, "model": MODEL}}, "outage.json")
    _, first = rh.to_review(rp, body, outage)
    for result in (first, vh.cont(rp, body, extra_env=outage)):
        decision = rh.decision(result)
        assert result.returncode == 2, result.stdout + result.stderr
        assert decision == {"decision": "blocked", "reason": "provider_unavailable", "category": "overloaded",
                            "retry_after": 0, "exhausted": False}, decision
    errors = _errors(rp, body)
    assert len(errors) == 2
    assert all(e["kind"] == "reviewer" and e["category"] == "overloaded" for e in errors)
    assert all(e["observed_from"] == "result" and e["observed_at"].endswith("Z") for e in errors)
    # The outage made no claude review (not even an unreadable one).
    assert "claude" not in [r["payload"]["reviewer"] for r in rh.reviews(rp, body)]
    healthy = rh.config(tmp_path, {"claude": {"model": MODEL}}, "healthy.json")
    done = vh.cont(rp, body, extra_env=healthy)
    assert rh.decision(done) == {"decision": "done"}, done.stdout + done.stderr
    assert len(_errors(rp, body)) == 2
    reserved = [r["payload"] for r in vh.of_type(rp, body, "attempt.reserved")]
    assert [(a["attempt"], a["cause"]) for a in reserved] == [(1, "initial")]
    calls = [r["payload"] for r in vh.of_type(rp, body, "cost.call") if r["payload"]["kind"] == "reviewer"]
    final = [c for c in calls if c["status"] != "incomplete"]
    assert {c["call_id"] for c in calls} == {c["call_id"] for c in final} and len(final) == len(calls) // 2
    error_calls = {e["call_id"] for e in _errors(rp, body)}
    last_claude = [c for c in final if c["model_requested"] == MODEL][-1]
    assert last_claude["call_id"] not in error_calls
    assert last_claude["model_requested"] == last_claude["model_observed"] == MODEL
    assert last_claude["status"] == "observed"
    renders = rh.reviewer_renders(rp, body)
    assert len(renders) == 6  # three jobs of two reviewers: the outage was respawned twice
    replay = sh.af(rp, "replay", "--run", body["run"])
    assert replay.returncode == 0 and json.loads(replay.stdout)["verdict"] == "reproduced", replay.stdout


def test_reviewer_respawn_waits_for_the_backoff_and_launches_nothing_before_it(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 해소 표·§32.x PR 15 재spawn(INV-1: 시계는 `continue` 관측 단계만 읽는다): backoff(1시간) 안의 `continue`는 reviewer를 띄우지도 `cost.call`·`provider.error`를 쓰지도 않고 `observed.review = "backoff"`·`retry_at`을 출력하며 Decision은 같은 `provider_unavailable`(exit 2)."""
    rp, body, _ = _setup(af_bin, tmp_path, [3600])
    outage = rh.config(tmp_path, {"claude": OVERLOADED}, "outage.json")
    _, first = rh.to_review(rp, body, outage)
    assert rh.decision(first)["reason"] == "provider_unavailable", first.stdout + first.stderr
    assert rh.decision(first)["retry_after"] == 3600
    launched = len(rh.launches(rp))
    ledger = sh.ledger_path(rp, body["run"]).read_bytes()
    waiting = vh.cont(rp, body, extra_env=rh.config(tmp_path, {}, "healthy.json"))
    assert waiting.returncode == 2
    report = sh.report(waiting)
    assert report["decision"] == rh.decision(first)
    assert report["observed"]["review"] == "backoff" and report["observed"]["retry_at"].endswith("Z")
    assert len(rh.launches(rp)) == launched
    assert sh.ledger_path(rp, body["run"]).read_bytes() == ledger


HOST = {"CLAUDECODE": "1"}
NOT_LOGGED_IN = {"stdout": "Not logged in \u00b7 Please run /login", "exit": 1, "usd": 0,
                 "envelope": {"is_error": True}}


def _diagnoses(rp, body) -> dict[int, Path]:
    directory = lf.run_dir(rp.common, body["run"]) / "review"
    return {int(p.name.split(".")[0]): p for p in directory.glob("*.unavailable.json")}


def test_a_login_failure_relaunches_no_reviewer_until_a_person_overrides(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 해소 표·§21(2027-01-02, agentflow-desk#5200): Claude reviewer의 `Not logged in · Please run /login`은 `provider.error{auth}` → `blocked{auth, retry_after: null, exhausted: true}`이고, 단순 `continue`는 이미 승인한 Codex도 Claude도 다시 띄우지 않는다; `review/<seq>.unavailable.json`이 남고, 로그인을 고친 사람의 `policy override provider_retry.max` 뒤 같은 run이 두 승인으로 `done`이다."""
    rp, body, _ = _setup(af_bin, tmp_path, [0])
    _, first = rh.to_review(rp, body, rh.config(tmp_path, {"claude": NOT_LOGGED_IN}))
    waits = {"decision": "blocked", "reason": "provider_unavailable", "category": "auth",
             "retry_after": None, "exhausted": True}
    assert rh.decision(first) == waits, first.stdout + first.stderr
    assert any(line.startswith("review_auth:") for line in first.stderr.splitlines())
    assert "af policy override provider_retry.max" in first.stderr
    [error] = vh.of_type(rp, body, "provider.error")
    [(seq, kept)] = _diagnoses(rp, body).items()
    assert seq == error["seq"] and kept.stat().st_mode & 0o777 == 0o600
    assert json.loads(kept.read_text()) == {"reviewer": "claude", "cause": "not_authenticated", "exit_code": 1,
                                            "signal": None, "evidence": None}
    assert len(rh.launches(rp, "codex")) == len(rh.launches(rp, "claude")) == 1
    renders = len(rh.reviewer_renders(rp, body))
    rh.config(tmp_path, {"claude": {"model": MODEL}})
    for _ in range(2):
        again = vh.cont(rp, body)
        assert rh.decision(again) == waits, again.stdout + again.stderr
    assert len(rh.reviewer_renders(rp, body)) == renders and len(_errors(rp, body)) == 1
    raised = sh.af(rp, "policy", "override", "provider_retry.max", "4", "--worktree", body["ws"]["name"],
                   "--run", body["run"], extra_env=HOST)
    assert raised.returncode == 0, raised.stdout + raised.stderr
    done = vh.cont(rp, body)
    assert rh.decision(done) == {"decision": "done"}, done.stdout + done.stderr
    replay = sh.af(rp, "replay", "--run", body["run"])
    assert json.loads(replay.stdout)["verdict"] == "reproduced", replay.stdout


def test_every_recorded_auth_failure_is_named_as_one(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §21·§35 14(2027-01-02, agentflow-desk#5200): reviewer `provider.error{auth}`이면 문구와 무관하게 진단 사본은 `not_authenticated`이고 `review_auth:`가 나온다."""
    for name, text, fields in (("revoked", "OAuth token revoked", {}), ("status", "refused", {"error_status": 401}),
                               ("kind", "refused", {"error": "authentication_failed"})):
        (tmp_path / name).mkdir()
        rp, body, _ = _setup(af_bin, tmp_path / name, [0])
        failing = {"stdout": text, "exit": 1, "usd": 0, "envelope": {"is_error": True, **fields}}
        _, result = rh.to_review(rp, body, rh.config(tmp_path / name, {"claude": failing}))
        assert [e["category"] for e in _errors(rp, body)] == ["auth"], name
        [kept] = _diagnoses(rp, body).values()
        assert json.loads(kept.read_text())["cause"] == "not_authenticated", name
        assert [l for l in result.stderr.splitlines() if l.startswith("review_auth:")], (name, result.stderr)


def test_an_outage_that_drops_a_verdict_still_keeps_a_diagnosis(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §21(2027-01-02, agentflow-desk#5200): 깨끗하게 끝나 판정을 냈어도 비소비 `provider.error`라 `evidence.review`가 없으면 진단 사본(`no_verdict`)이 남는다."""
    rp, body, _ = _setup(af_bin, tmp_path, [30])
    dropped = {**OVERLOADED, "stdout": "verdict: approve\n", "exit": 0}
    rh.to_review(rp, body, rh.config(tmp_path, {"claude": dropped}))
    [error] = vh.of_type(rp, body, "provider.error")
    [(seq, kept)] = _diagnoses(rp, body).items()
    assert seq == error["seq"] and json.loads(kept.read_text())["cause"] == "no_verdict"
    assert "claude" not in [r["payload"]["reviewer"] for r in rh.reviews(rp, body)]


def test_an_outage_keeps_its_redacted_diagnosis_and_its_retry(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §21(2027-01-02, agentflow-desk#5200): `evidence.review`가 없는 일시 장애도 `provider.error`의 seq로 `review/<seq>.unavailable.json`을 남기고(비밀 줄은 `<redacted>`), Decision은 지금처럼 backoff 재시도다."""
    secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    rp, body, _ = _setup(af_bin, tmp_path, [30])
    table = {"claude": {**OVERLOADED, "stderr": f"EPERM: cannot use {secret}\n"}}
    _, result = rh.to_review(rp, body, rh.config(tmp_path, table))
    assert rh.decision(result) == {"decision": "blocked", "reason": "provider_unavailable", "category": "overloaded",
                                   "retry_after": 30, "exhausted": False}, result.stdout + result.stderr
    [error] = vh.of_type(rp, body, "provider.error")
    [(seq, kept)] = _diagnoses(rp, body).items()
    assert seq == error["seq"] and kept.stat().st_mode & 0o777 == 0o600
    assert json.loads(kept.read_text()) == {"reviewer": "claude", "cause": "access_denied", "exit_code": 1,
                                            "signal": None, "evidence": "<redacted>"}
    assert secret not in kept.read_text() + result.stdout + result.stderr


# --- the provider_retry generation property ---------------------------------------------

BACKOFF = [30, 120, 600]
CONSUMING = ("context_limit", "max_output_tokens", "invalid_output")
NON_CONSUMING = ("rate_limit", "overloaded", "server_error", "timeout", "unknown", "auth", "spend_cap",
                 "response_incomplete", "model_not_found")


def _program(rng: random.Random) -> list[tuple]:
    steps: list[tuple] = []
    calls = 0
    for _ in range(rng.randint(1, 9)):
        kind = rng.choice(("err", "err", "err", "ok", "pre", "blocked", "override"))
        calls += 1
        if kind == "err":
            category = rng.choice(NON_CONSUMING + CONSUMING[:1])
            reused = [s[1] for s in steps if s[0] == "err"]
            call = rng.choice(reused) if reused and rng.random() < 0.2 else f"e{calls}"
            steps.append(("err", call, category, rng.choice((None, None, 7))))
        elif kind == "ok":
            pool = [s[1] for s in steps if s[0] in ("err", "pre")]
            call = rng.choice(pool) if pool and rng.random() < 0.4 else f"s{calls}"
            steps.append(("ok", call, rng.choice((1, 1, 1, None, 2))))
        elif kind == "pre":
            steps.append(("pre", f"p{calls}"))
        elif kind == "blocked":
            steps.append(("blocked",))
        else:
            steps.append(("override", rng.randint(0, 6), rng.random() < 0.6))
    return steps


def _records(steps: list[tuple]) -> list[dict]:
    out = []
    for step in steps:
        if step[0] == "err":
            out.append(lf.provider_error(step[1], step[2], retry_after_s=step[3]))
        elif step[0] == "ok":
            out.append(lf.cost_call(step[1], attempt=step[2]))
        elif step[0] == "pre":
            out.append(lf.cost_call(step[1], status="incomplete"))
        elif step[0] == "blocked":
            out.append(lf.run_blocked("provider_unavailable", category="overloaded", retry_after=None,
                                      exhausted=False))
        else:
            out.append(lf.policy_override("provider_retry.max", step[1], effective=step[2]))
    return out


def _oracle(steps: list[tuple]) -> dict | None:
    """The blocking Decision of the work slot `(i3, worker, t1)` at attempt 1, or `None` (not provider-blocked)."""
    errors, category, retry_after, error_calls, last = 0, None, None, set(), -1
    prerecorded: dict[str, int] = {}
    maximum = 3
    for seq, step in enumerate(steps):
        if step[0] == "err" and step[2] not in CONSUMING:
            errors += 1
            category, retry_after, last = step[2], step[3], seq
            error_calls.add(step[1])
        elif step[0] == "pre":
            prerecorded.setdefault(step[1], seq)
        elif step[0] == "ok" and errors:
            spawned_before = prerecorded.get(step[1], seq) < last
            if step[1] not in error_calls and not spawned_before and step[2] == 1:
                errors, category, retry_after = 0, None, None
        elif step[0] == "override" and step[2]:
            maximum = step[1]
    if not errors:
        return None
    return {"decision": "blocked", "reason": "provider_unavailable", "category": category,
            "retry_after": retry_after if retry_after is not None else BACKOFF[min(errors - 1, len(BACKOFF) - 1)],
            "exhausted": errors > maximum}


def test_provider_retry_generation_matches_the_oracle_on_random_ledgers(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5·§6 해소 표·§32.2 (6)·§32.x PR 15 generation property: 무작위 열(seed 고정 64개)의 `provider.error`(category·call_id 재사용 포함)·성공 관측(오류 call_id·오류 앞 선기록 호출·attempt 불일치 포함)·`run.blocked`·`policy.override{effective: true|false}`에서 `replay`의 최종 Decision이 독립 oracle과 같다 — 현 generation 오류 수 = 마지막 유효 성공 이후 비소비 오류 수, `exhausted = 수 > 유효 max`, `retry_after = retry_after_s ∨ backoff[min(수-1, 마지막)]`, `run.blocked`·`effective: false`는 초기화·상향 없음."""
    repo = gh.repo(af_bin, tmp_path)
    rng = random.Random(15_529)
    base = gh.Run(af_bin, repo, 1, lf.base_run())
    _, quiet = base.replay()
    assert quiet["final"]["decision"] != "blocked"
    for n in range(2, 66):
        steps = _program(rng)
        run = gh.Run(af_bin, repo, n, [*lf.base_run(), *_records(steps)])
        code, body = run.replay()
        assert code in (0, 1, 2), (steps, body)
        expected = _oracle(steps)
        assert body["final"] == (expected or quiet["final"]), (steps, body["final"], expected)


def test_status_board_reports_provider_block_from_real_ledgers(af_bin: Path, tmp_path: Path):
    repo = gh.repo(af_bin, tmp_path)
    auth_run = gh.Run(af_bin, repo, 101, [
        *lf.base_run(),
        lf.provider_error("e-auth", "auth", kind="reviewer"),
        lf.provider_error("e-rl", "rate_limit", kind="reviewer", retry_after_s=15),
    ])
    auth_seq = next(r["seq"] for r in auth_run.records() if r["type"] == "provider.error" and r["payload"]["call_id"] == "e-auth")

    rl_run = gh.Run(af_bin, repo, 102, [
        *lf.base_run(),
        lf.provider_error("e-rl-only", "rate_limit", retry_after_s=None),
    ])
    rl_rec = next(r for r in rl_run.records() if r["type"] == "provider.error")
    from datetime import datetime
    rl_epoch = int(datetime.fromisoformat(rl_rec["ts"].replace("Z", "+00:00")).timestamp())

    paused_run = gh.Run(af_bin, repo, 103, [
        *lf.base_run(),
        lf.provider_error("e-paused", "auth"),
        lf.rec("run.paused", {"cause": "user"}, who=lf.actor("human")),
    ])

    intent_run = gh.Run(af_bin, repo, 104, [
        *lf.base_run(),
        lf.provider_error("e-intent", "auth"),
    ])
    (lf.run_dir(repo / ".git", intent_run.run) / "abort.intent").write_text(
        json.dumps({"schema": 1, "run": intent_run.run, "cause": "user", "ts": 1761523200}) + "\n",
        encoding="utf-8",
    )

    res = gh.af(af_bin, repo, "status", "--board")
    assert res.returncode == 0, res.stdout + res.stderr
    board = json.loads(res.stdout)
    by_id = {row["run"]: row for row in board["runs"]}

    assert by_id[auth_run.run]["provider_block"] == {
        "category": "auth",
        "exhausted": True,
        "retry_at": None,
        "error_seq": auth_seq,
    }, by_id[auth_run.run]

    assert by_id[rl_run.run]["provider_block"] == {
        "category": "rate_limit",
        "exhausted": False,
        "retry_at": rl_epoch + BACKOFF[0],
        "error_seq": rl_rec["seq"],
    }, by_id[rl_run.run]

    assert by_id[paused_run.run]["desired"] == "paused", by_id[paused_run.run]
    assert by_id[paused_run.run]["provider_block"] is None, by_id[paused_run.run]

    assert by_id[intent_run.run]["desired"] == "aborted", by_id[intent_run.run]
    assert by_id[intent_run.run]["intent_pending"] is True, by_id[intent_run.run]
    assert by_id[intent_run.run]["provider_block"] is None, by_id[intent_run.run]
