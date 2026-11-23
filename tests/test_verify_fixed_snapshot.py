"""§9 / #98 B4: fixed-SHA verify under live tracked/untracked edits.

Black-box four-case experiment promoted after the normal binary passed all
cases and a separate live-read mutant passed both controls then failed the
live-edit treatment on actual Linux. No product test flag or fixture bypass.
"""
from __future__ import annotations

import hashlib
import json
import subprocess
import uuid
from pathlib import Path

import time

from workflow_observer import records as checked_records


def save(path: Path, value) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n")


def run_case(binary: Path, out: Path, expected: str, treatment: bool, marker: Path) -> dict:
    import install_helpers as ih
    import start_helpers as sh
    import verify_helpers as vh

    case = out / f"{expected}-{'live-edit' if treatment else 'control'}"
    case.mkdir(parents=True)
    marker.unlink(missing_ok=True)
    answer = 0 if expected == "green" else 1
    # Delayed reads make both tracked edits and untracked import shadows
    # capable of flipping the result if the gate accidentally uses the live ws.
    program = vh.gate_script(f"""
import pathlib, sys, time
pathlib.Path({str(marker)!r}).write_text('gate-running')
time.sleep(3)
sys.path.append('lib')
import fixture_helper
answer = int(pathlib.Path('answer.txt').read_text().strip())
ok = answer == 0 and fixture_helper.value() == 0
junit([('test_fixed_snapshot', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")
    rp, body = vh.setup(binary, case / "fixture", [vh.gate("test", ["python3", "gate.py"])],
                        files={"gate.py": program, "answer.txt": f"{answer}\n",
                               "lib/fixture_helper.py": "def value():\n    return 0\n"},
                        judge_inputs=["gate.py"])
    sha = vh.work(rp, body, {"work.txt": "fixed work\n"})
    ws = vh.ws(body)
    tree = rp.git("rev-parse", f"{sha}^{{tree}}", cwd=ws)
    (case / "answer-before.txt").write_bytes((ws / "answer.txt").read_bytes())
    save(case / "untracked-before.json", {"fixture_helper.py": (ws / "fixture_helper.py").exists()})
    ledger_path = vh.run_dir(rp, body) / "ledger.jsonl"
    (case / "ledger-before.jsonl").write_bytes(ledger_path.read_bytes())
    save(case / "input.json", {"run": body["run"], "sha": sha, "tree": tree,
                              "ws": str(ws), "expected": expected, "treatment": treatment,
                              "seed": 0, "marker": str(marker)})
    process = subprocess.Popen([str(rp.binary), "continue", "--run", body["run"]],
                               cwd=rp.leader, env=ih.env(rp.home), text=True,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                               start_new_session=True)
    seen = False
    try:
        deadline = time.monotonic() + 40
        while time.monotonic() < deadline:
            if marker.exists():
                seen = True
                break
            if process.poll() is not None:
                break
            time.sleep(0.02)
        if not seen:
            if process.poll() is None:
                process.kill()
            output, error = process.communicate(timeout=15)
            (case / "stdout.txt").write_text(output)
            (case / "stderr.txt").write_text(error)
            (case / "ledger-after.jsonl").write_bytes(ledger_path.read_bytes())
            for record in vh.results(rp, body):
                raw = vh.run_dir(rp, body) / "verify" / f"{record['seq']}.json"
                if raw.is_file():
                    (case / f"verify-{record['seq']}.raw.json").write_bytes(raw.read_bytes())
            raise AssertionError(f"gate did not reach observation point; af rc={process.returncode}; raw output retained")
        events = ["normal continue", "private gate announced it was running"]
        if treatment:
            # For green, both tracked and shadow changes would make a live
            # checkout fail. For fail, the tracked change would make it green.
            (ws / "answer.txt").write_text(f"{1 - answer}\n")
            (ws / "fixture_helper.py").write_text(
                f"def value():\n    return {1 if expected == 'green' else 0}\n")
            events += ["edited tracked answer.txt in live ws", "created untracked fixture_helper.py in live ws"]
        stdout, stderr = process.communicate(timeout=120)
    finally:
        if process.poll() is None:
            process.kill()
            process.communicate(timeout=15)
        marker.unlink(missing_ok=True)
    (case / "stdout.txt").write_text(stdout)
    (case / "stderr.txt").write_text(stderr)
    (case / "ledger-after.jsonl").write_bytes(ledger_path.read_bytes())
    (case / "answer-after.txt").write_bytes((ws / "answer.txt").read_bytes())
    if (ws / "fixture_helper.py").exists():
        (case / "fixture-helper-after.py").write_bytes((ws / "fixture_helper.py").read_bytes())
    receipt = vh.receipt(rp, body)
    save(case / "receipt.json", receipt)
    save(case / "events.json", events + ["continue returned", "read independent ledger and receipt"])
    status = rp.git("status", "--porcelain", "--untracked-files=all", cwd=ws)
    (case / "live-status.txt").write_text(status + "\n")
    after = ledger_path.read_bytes()
    assert after.startswith((case / "ledger-before.jsonl").read_bytes()), "ledger rewrote its prefix"
    chain = checked_records(ledger_path)
    records = [row for row in chain if row["type"] == "evidence.verify" and row["payload"]["result"] != "incomplete"]
    assert records, "no terminal verify result"
    # The pinned default rerun_on_fail produces two terminal failure records.
    # Inspect both, rather than mistaking that supported retry for a defect.
    for record in records:
        observed = record["payload"]
        observed_receipt = vh.receipt(rp, body, record["seq"])
        save(case / f"verify-{record['seq']}-receipt.json", observed_receipt)
        receipt_bytes = (vh.run_dir(rp, body) / "verify" / f"{record['seq']}.json").read_bytes()
        (case / f"verify-{record['seq']}.raw.json").write_bytes(receipt_bytes)
        assert hashlib.sha256(receipt_bytes).hexdigest() == observed["receipt"]["sha256"]
        assert len(receipt_bytes) == observed["receipt"]["bytes"]
        assert observed["result"] == expected, observed
        assert observed["tree_hash"] == tree and observed["sha"] == sha, observed
        assert observed_receipt["sha"] == sha and observed_receipt["result"] == expected, observed_receipt
    final = records[-1]["payload"]
    assert final["result"] == expected, final
    assert final["tree_hash"] == tree, final
    assert final["sha"] == sha, final
    assert receipt["sha"] == sha and receipt["result"] == expected, receipt
    assert all(g.get("outcome") != "invalid" for g in receipt["gates"]), receipt
    if treatment:
        assert any(line.strip() == "M answer.txt" for line in status.splitlines()) and "?? fixture_helper.py" in status, status
    result = {"case": case.name, "expected": expected, "actual": final["result"],
              "sha": sha, "tree_hash": tree, "returncode": process.returncode,
              "live_edits_preserved": treatment, "receipt": str(case / "receipt.json"),
              "verify_results": [r["payload"]["result"] for r in records],
              "verify_result_count": len(records),
              "decision": sh.report(subprocess.CompletedProcess([], process.returncode, stdout, stderr))["decision"],
              "receipt_gate_outcomes": [g["outcome"] for g in receipt["gates"]]}
    save(case / "result.json", result)
    return result


def test_fixed_sha_verify_preserves_outcomes_during_live_workspace_edits(af_bin: Path, tmp_path: Path):
    pairs = {"green": [], "fail": []}
    # Reuse each pair's marker so gate.py has identical committed bytes.
    # Each pytest invocation still gets its own independent observation paths.
    markers = {expected: Path("/dev/shm") / f"af-fixed-snapshot-{uuid.uuid4().hex}"
               for expected in pairs}
    try:
        # Both no-edit controls precede treatment, so an unavailable gate cannot
        # be mistaken for a sensitive live-input counterexample.
        for treatment in (False, True):
            for expected in ("green", "fail"):
                result = run_case(af_bin, tmp_path, expected, treatment, markers[expected])
                pairs[expected].append(result)
        for control, treatment in pairs.values():
            # Commit metadata can differ across independent fixture histories;
            # each receipt already checks its own pinned SHA above.
            assert control["tree_hash"] == treatment["tree_hash"]
            assert control["receipt_gate_outcomes"] == treatment["receipt_gate_outcomes"]
            assert control["verify_results"] == treatment["verify_results"]
    finally:
        for marker in markers.values():
            marker.unlink(missing_ok=True)
