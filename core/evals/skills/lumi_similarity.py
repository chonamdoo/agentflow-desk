"""Post-hoc screen similarity of the S5 web pilot (design §17 S5 화면 유사도 —
report only, never a verdict): for every finished run, capture the fixed
screens of its graded tree with the task's `score.py --screens` and compare
them with the task's reference screens through its `checks/ui_similarity.py`.
A task without reference captures gets them once from its reference build.

usage: python3 lumi_similarity.py <pilot out dir>
"""

from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import lumi_pilot as lp  # noqa: E402


def _env(home: Path) -> dict:
    home.mkdir(parents=True, exist_ok=True)
    return {"PATH": f"{Path(lp.NODE).parent}:/usr/bin:/bin", "HOME": str(home), "PYTHONDONTWRITEBYTECODE": "1",
            "PLAYWRIGHT_BROWSERS_PATH": "/opt/pw-browsers"}


def screens(task: str, tree: Path, out: Path) -> bool:
    done = subprocess.run([sys.executable, "-I", "-B", str(lp.LUMI / task / "score.py"), "--build", str(tree),
                           "--screens", str(out)], env=_env(out.parent / "screens-home"),
                          capture_output=True, text=True, timeout=3600)
    (out.parent / "screens.log").write_text(done.stdout + done.stderr, encoding="utf-8")
    return done.returncode == 0 and out.is_dir()


def reference(task: str, work: Path) -> Path:
    shipped = lp.LUMI / task / "captures" / "reference"
    if shipped.is_dir() and any(shipped.iterdir()):
        return shipped
    made = work / "reference-screens" / task / "screens"
    if not made.is_dir():
        made.parent.mkdir(parents=True, exist_ok=True)
        if not screens(task, lp.LUMI / task / "reference", made):
            raise RuntimeError(f"{task}: reference screens failed (see {made.parent / 'screens.log'})")
    return made


def compare(task: str, ref: Path, cand: Path, out: Path) -> dict:
    done = subprocess.run([sys.executable, "-I", "-B", str(lp.LUMI / task / "checks" / "ui_similarity.py"),
                           "--reference", str(ref), "--candidate", str(cand), "--output", str(out)],
                          env=_env(out.parent / "sim-home"), capture_output=True, text=True, timeout=1800)
    return json.loads(out.read_text()) if out.is_file() else {"error": (done.stdout + done.stderr)[-1500:]}


def main(out: Path) -> int:
    rows = [json.loads(line) for line in (out / "results.jsonl").read_text().splitlines() if line.strip()]
    sink = (out / "similarity.jsonl").open("a", encoding="utf-8")
    for row in rows:
        if "error" in row:
            continue
        run_dir = out / "runs" / f"{row['task']}-{row['arm']}" / "graded"
        cand = run_dir / "screens"
        ok = cand.is_dir() or screens(row["task"], run_dir / "tree", cand)
        result = compare(row["task"], reference(row["task"], out), cand, run_dir / "similarity.json") if ok \
            else {"error": "candidate screens failed"}
        line = {"task": row["task"], "arm": row["arm"], "similarity": result}
        sink.write(json.dumps(line, sort_keys=True) + "\n")
        sink.flush()
        print(row["task"], row["arm"], json.dumps(result)[:300], flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1])))
