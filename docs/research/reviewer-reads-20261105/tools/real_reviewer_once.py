"""One `af continue` review job with real provider CLIs pinned (G-1 raw capture).

Usage: python3 real_reviewer_once.py <af binary> <work dir> claude=<path> codex=<path>
Runs the same installed-leader setup as tests/review_helpers.setup, with the
real CLIs as the pinned reviewers, in the clean test environment
(PATH, HOME=<work>/home, LC_ALL only: no provider credential, no proxy).
Prints the review decision and the per-reviewer evidence verdicts only.
"""
import json, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "tests"))
import review_helpers as rh, start_helpers as sh, verify_helpers as vh

af, work = Path(sys.argv[1]), Path(sys.argv[2])
pins = dict(a.split("=", 1) for a in sys.argv[3:])
work.mkdir(parents=True, exist_ok=True)
files = {"gate.py": rh.PASS_GATE}
rp = sh.setup(af, work, files=files, install_args=rh.install_args({k: Path(v) for k, v in pins.items()}))
sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.write(work / "spec.md", rh.SPEC)))
sh.to_work(rp, body["run"], None, ws=sh.ws_of(body))
sha, result = rh.to_review(rp, body)
print(json.dumps({"exit": result.returncode,
                  "reviews": [{"reviewer": r["payload"].get("reviewer"), "verdict": r["payload"].get("verdict")}
                              for r in rh.reviews(rp, body)]}, indent=1))
