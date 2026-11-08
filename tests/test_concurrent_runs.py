"""#98 B3 (#12 O-17): two different runs' controller verify and review jobs, run
at the same time, give the same results as each run alone — no shared tmp,
port, HOME, runtime root or cache leaks one job's outcome into the other."""
from __future__ import annotations

import threading
from pathlib import Path

import review_helpers as rh
import verify_helpers as vh


def _outcome(rp, body, result) -> dict:
    records = vh.records(rp, body)
    verify = sorted(r["payload"]["result"] for r in records if r["type"] == "evidence.verify")
    reviews = sorted((r["payload"]["reviewer"], r["payload"]["verdict"])
                     for r in records if r["type"] == "evidence.review")
    return {"decision": rh.decision(result), "verify": verify, "reviews": reviews}


def _prepared(af_bin: Path, root: Path, verdict: str):
    rp, body, _ = rh.setup(af_bin, root)
    table = {"*": {"stdout": f"## Review\nchecked\n\nverdict: {verdict}\n"}}
    return rp, body, rh.config(root, table)


def test_two_runs_verify_and_review_at_once_as_they_do_alone(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #98 B3(#12 O-17, 2026-11-08): 서로 다른 두 run의 verify와 review job을 동시에 돌린 결과(Decision, verify 결과, 리뷰어별 판정)가 각 run을 단독으로 돌린 결과와 같다. 한 run은 approve, 다른 run은 request-changes로 갈라 두어 결과가 섞이면 드러나게 했다."""
    alone = {}
    for name, verdict in (("a", "approve"), ("b", "request-changes")):
        rp, body, env = _prepared(af_bin, tmp_path / f"alone-{name}", verdict)
        _, result = rh.to_review(rp, body, env)
        alone[name] = _outcome(rp, body, result)
    assert alone["a"]["decision"] != alone["b"]["decision"], alone

    prepared = {name: _prepared(af_bin, tmp_path / f"together-{name}", verdict)
                for name, verdict in (("a", "approve"), ("b", "request-changes"))}
    together, errors = {}, []
    barrier = threading.Barrier(2)

    def drive(name):
        try:
            rp, body, env = prepared[name]
            barrier.wait(timeout=30)
            _, result = rh.to_review(rp, body, env)
            together[name] = _outcome(rp, body, result)
        except Exception as e:  # noqa: BLE001 — surfaced below
            errors.append((name, repr(e)))

    threads = [threading.Thread(target=drive, args=(n,)) for n in ("a", "b")]
    for t in threads:
        t.start()
    for t in threads:
        t.join(timeout=300)
    assert not errors, errors
    assert together == alone, (together, alone)
