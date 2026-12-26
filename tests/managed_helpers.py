"""Real managed CLI fixtures; provider processes execute under the real kernel."""
from __future__ import annotations
import json
import os
import subprocess
import time
from pathlib import Path
import install_helpers as ih
import start_helpers as sh

PROVIDER = '''#!/usr/bin/python3 -I
import runpy, sys
if sys.argv[1:] == ["--version"]:
    print("fixture-managed-provider 1.0")
else:
    runpy.run_path("worker.py", run_name="__main__")
'''
FINISH = '''
def git(*args):
    return subprocess.check_output(["/usr/bin/git", "-c", "user.name=w", "-c", "user.email=w@e", "-c", "commit.gpgsign=false", *args], text=True).strip()
Path("result.txt").write_text("first\\n")
git("add", "result.txt")
git("commit", "-q", "-m", "RED")
red = git("rev-parse", "HEAD")
Path("result.txt").write_text("second\\n")
git("add", "result.txt")
git("commit", "-q", "-m", "GREEN")
git("commit", "-q", "--allow-empty", "-m", "empty rebuttal")
sha = git("rev-parse", "HEAD")
binding = json.loads(os.environ["AF_MANAGED_BINDING"])
binding["sha"] = sha
Path("history.json").write_text(json.dumps({"red": red, "sha": sha}))
Path(".agent-flow-scratch").mkdir(exist_ok=True)
Path(".agent-flow-scratch/handoff.json").write_text(json.dumps({"schema": 1, "binding": binding, "objective": "fixture work", "open_decisions": [], "final": True}))
print("fixture worker finished")
'''
PRELUDE = 'import json, os, subprocess, sys, time\nfrom pathlib import Path\n'

def setup(af_bin: Path, tmp: Path, program: str = FINISH, *, title: str | None = None, configure=None,
          worker: tuple[str, ...] = ("--model", "worker=codex:gpt-6.1-sol")):
    provider = sh.write(tmp / "provider", PROVIDER)
    provider.chmod(0o755)
    rp = sh.setup(af_bin, tmp, files={"worker.py": PRELUDE + program}, install_args=("--toolchain", f"codex={provider}"))
    if configure is not None: configure(rp)
    body, _ = sh.ok_start(rp, "--managed", "--profile", "generic", *worker, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.commit_spec(rp, ws)
    result = sh.cont(rp, run)
    assert result.returncode == 0, result.stdout + result.stderr
    plan = sh.plan_body()
    if title is not None: plan["tasks"][0]["title"] = title
    result = sh.submit_plan(rp, run, plan)
    assert result.returncode == 0, result.stdout + result.stderr
    result = sh.cont(rp, run)
    assert sh.report(result)["decision"] == {"decision": "spawn"}, result.stdout + result.stderr
    return rp, body


def start(rp, body, extra=None):
    return subprocess.Popen([str(rp.binary), "run-tasks", "--run", body["run"], "--provider", "codex"], cwd=rp.leader, env=ih.env(rp.home, {"GIT_DIR": str(rp.common), "GIT_WORK_TREE": str(rp.leader), "AF_CONTROLLER_ENV_CANARY": "must-not-leak", **(extra or {})}), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, start_new_session=True)


def records(rp, body, kind):
    return sh.of_type(rp, body["run"], kind)


def wait(predicate, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(.025)
    raise AssertionError("managed fixture condition was not observed")


def allocated(rp, body):
    return wait(lambda: records(rp, body, "managed.allocated"))[0]["payload"]


def finish(process):
    out, err = process.communicate(timeout=45)
    assert process.returncode == 0, out + err
    return json.loads(out.splitlines()[0])
