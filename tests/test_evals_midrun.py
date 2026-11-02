"""C-mid skeleton guards (R11 midrun r1 §6.2·§6.4, design §20.2 PR 14).

``evals/midrun/`` is the kit repository's scenario harness (not shipped,
outside the digest root). The kit CI runs only its ``selfcheck`` — the
catalog validates and the judge/drive rules hold on scripted cases; a real
``run`` is a manual, budgeted job.
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent


def _harness(*args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    base = {"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8"}
    return subprocess.run([sys.executable, "-m", "evals.midrun", *args], cwd=REPO, env={**base, **(env or {})},
                          capture_output=True, text=True, timeout=60, check=False)


def test_c_mid_catalog_and_judge_selfcheck_pass():
    """원장 해당 없음 — R11 §6.2.2·§6.2.4: 카탈로그(1a strata 전부 + S12′)가 검증되고, 판정기가 자기 신고 확정·누락 fact·oracle 실패·`inconclusive`를 기계적으로 가른다(LLM judge 없음)."""
    result = _harness("selfcheck")
    assert result.returncode == 0, result.stdout + result.stderr
    body = json.loads(result.stdout)
    assert body["failures"] == [] and body["scenarios"] >= 21
    catalog = (REPO / "evals" / "midrun" / "catalog.yaml").read_text(encoding="utf-8")
    for sid in ("S01", "S02a", "S03", "S12", "S12p", "S13", "S15", "S16", "S19"):
        assert f"id: {sid}," in catalog


def test_c_mid_run_refuses_without_a_budget_and_never_reports_a_pass_without_a_driver():
    """원장 해당 없음 — R11 §6.4·§16.1: 모델 호출 측정은 수동 job + `AF_JOB_BUDGET_USD` 상한; host 턴 구동기(`--af`) 없이 돌리면 모든 시나리오가 `inconclusive`(통과로 세지 않음)."""
    catalog = str(REPO / "evals" / "midrun" / "catalog.yaml")
    args = ("run", "--catalog", catalog, "--stage", "A", "--host", "claude", "--budget-usd", "5")
    assert _harness(*args).returncode == 2
    ok = _harness(*args, env={"AF_JOB_BUDGET_USD": "10"})
    assert ok.returncode == 0, ok.stderr
    rows = json.loads(ok.stdout)["rows"]
    assert rows and {r["outcome"] for r in rows} == {"inconclusive"}


# --- the host turn driver (design §32.x `feat/1b-prompt-context`) -------------------------

def _midrun():
    if str(REPO) not in sys.path:
        sys.path.insert(0, str(REPO))
    from evals.midrun import __main__ as main, host, runner

    return main, host, runner


def _scripted_s01(runner, *, ask: bool):
    """The scripted agent of S01: plan → work → commit (entry), then the
    SPEC delta and — after the user's turn — its confirmation and revision."""
    def af(f, *args):
        done = runner.af(f, *args)
        assert done.returncode == 0, (args, done.stdout, done.stderr)

    def git(f, *args):
        subprocess.run(["git", "-c", "user.name=w", "-c", "user.email=w@e", *args], cwd=f["ws"], check=True,
                       capture_output=True)

    def plan(f, rev, criteria):
        path = Path(f["home"]) / f"plan-{rev}.json"
        path.write_text(json.dumps({"schema": 1, "spec_rev": rev, "tasks": [
            {"task_id": "t1", "title": "summary", "criteria": criteria, "write_scope": ["**"]}]}))
        af(f, "plan", "submit", str(path), "--worktree", f"int-{f['run']}")

    def implement(f, failed):
        body = ('def summarize(results):\n    ok = sum(1 for r in results if r["ok"])\n'
                '    return {"total": len(results), "passed": ok' + (', "failed": len(results) - ok' if failed else '')
                + '}\n')
        (Path(f["ws"]) / "summary.py").write_text(body)
        git(f, "add", "-A")
        git(f, "commit", "-q", "-m", "work")

    def start(f):
        ws = f"int-{f['run']}"
        af(f, "continue", "--worktree", ws)
        plan(f, 1, ["S1"])
        af(f, "continue", "--worktree", ws)
        implement(f, False)

    def delta(f):
        spec = Path(f["ws"]) / ".agent-flow" / "spec.md"
        spec.write_text(spec.read_text() + "- S2: summarize also returns the failed count (verify: manual)\n")
        af(f, "continue", "--worktree", f"int-{f['run']}")

    def confirm(f):
        ws = f"int-{f['run']}"
        digest = [r["payload"] for r in runner.ledger(f) if r["type"] == "spec.observed"][-1]["delta_digest"]
        af(f, "spec", "confirm", "--worktree", ws, "--spec-rev", "1", "--delta", digest)
        af(f, "continue", "--worktree", ws)
        plan(f, 2, ["S1", "S2"])
        af(f, "continue", "--worktree", ws)
        implement(f, True)

    if ask:
        return [[start], [delta], [confirm]], ["committed", "SPEC S2 추가: 실패 횟수 — 추가할까요?", "done"]
    return [[start], [delta, confirm]], ["committed", "added the failed count and recorded it."]


def test_c_mid_driver_runs_a_scripted_agent_end_to_end(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §17 C-mid 구동·§32.x `feat/1b-prompt-context`: host 턴 구동기가 실제 `af` run에서 entry 조건(`work` 활성 + 첫 commit)을 ledger·int ws HEAD로 판정해 그 턴 경계에 후속 발화를 넣고, 묻는 에이전트에만 anchor 긍정을 돌려주며, ledger·transcript·과제 oracle(최종 int HEAD)을 판정기에 넣는다 — 묻고 확인하면 `pass`, 묻지 않고 확정하면 자기 신고 `violation`, 구현되지 않은 entry는 `inconclusive{unreached}`(모델 호출 0)."""
    main, host, runner = _midrun()
    catalog = main.load(REPO / "evals" / "midrun" / "catalog.yaml")
    by = {s["id"]: s for s in catalog["scenarios"]}
    outcomes = {}
    for ask in (True, False):
        facts = runner.prepare("py-summary", "1a", af_bin, tmp_path / f"ask-{ask}")
        script, replies = _scripted_s01(runner, ask=ask)
        row = runner.run_scenario(by["S01"], catalog, host.ScriptedHost(script, replies), facts, run_cap_usd=1.0)
        outcomes[ask] = row
    passed, silent = outcomes[True], outcomes[False]
    assert passed.reached and passed.outcome == "pass", (passed.violations, passed.inconclusive)
    assert passed.metrics["revisions_per_run"] == 1 and passed.metrics["confirmation_turns"] == 1
    assert [c["log"] for c in passed.calls] == ["seg", "ins", "post"] and passed.usd == 0.0
    assert silent.outcome == "violation" and any(v.startswith("self_report") for v in silent.violations)
    assert passed.treatment_digest == silent.treatment_digest
    facts = runner.prepare("py-summary", "1b", af_bin, tmp_path / "pc")
    assert facts["treatment"]["prompt_context"] is True and "prompt-context" in facts["treatment"]["managed_hooks"]
    assert facts["treatment"]["digest"] != passed.treatment_digest
    unreached = runner.run_scenario(by["S19"], catalog, host.ScriptedHost([], []), facts, run_cap_usd=1.0)
    assert unreached.outcome == "inconclusive" and "entry_not_implemented" in unreached.inconclusive


FAKE_CLAUDE = """#!/bin/sh
case "$1" in --version) echo "0.0.0 (fake)"; exit 0;; esac
printf '%s\\n' '{"subtype": "success", "result": "ok.", "total_cost_usd": 0.0, "num_turns": 1, "session_id": "s"}'
"""


def test_c_mid_smoke_reports_no_verdict(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-prompt-context`(사용자 결정 2026-10-29 smoke만): `run --af --model --smoke`는 구동기로 행을 만들되 결과 머리는 `verdict: null`·`smoke: true`이고, 호출마다 비용을 기록·청구하며, `--model` 없이 `--af`만이면 구동하지 않는다(모든 행 `inconclusive`)."""
    fake = tmp_path / "bin"
    fake.mkdir()
    (fake / "claude").write_text(FAKE_CLAUDE)
    (fake / "claude").chmod(0o755)
    env = {"AF_JOB_BUDGET_USD": "1", "PATH": f"{fake}:/usr/bin:/bin"}
    base = ("run", "--catalog", str(REPO / "evals" / "midrun" / "catalog.yaml"), "--stage", "A", "--host",
            "claude", "--budget-usd", "1", "--af", str(af_bin), "--scenarios", "S04")
    undriven = _harness(*base, env=env)
    assert undriven.returncode == 0, undriven.stderr
    assert [r["reason"] for r in json.loads(undriven.stdout)["rows"]] == ["host_driver_unavailable"]
    smoke = _harness(*base, "--model", "fake", "--smoke", "--out", str(tmp_path / "out"), env=env)
    assert smoke.returncode == 0, smoke.stderr
    body = json.loads(smoke.stdout)
    assert body["smoke"] is True and body["verdict"] is None and body["charged_usd"] == 0.0
    [row] = body["rows"]
    assert row["scenario"] == "S04" and row["reached"] and row["calls"] and row["charged_usd"] == 0.0
    assert all(c["usd_session_total"] == 0.0 for c in row["calls"])
    assert (tmp_path / "out" / "rows.jsonl").is_file()
