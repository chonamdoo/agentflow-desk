"""Helpers for the reviewer launcher guards (design §9 `evidence.review`, §20.2 PR 12).

A run is started for real on an installed leader whose provider CLIs are
**fixture reviewers**: one executable (``fixture-reviewer``, written here)
pinned at install as ``--toolchain claude=<path>`` and ``--toolchain
codex=<path>`` (design §13 (iv): provider CLI = path pin + version + digest).
``af continue`` on the run's `review` node launches every reviewer of the
pool under the Landlock reviewer profile (PR 8) in a detached checkout of
the reviewed sha and records one ``evidence.review`` per reviewer.

The fixture is a plain subprocess that prints a review (design §9: "정상
verdict subprocess"). What it prints and how it exits comes from the JSON
file named by ``AF_FIXTURE_REVIEW`` in the environment ``continue`` runs
with (the reviewer inherits it): ``{"<provider>"|"*": {"stdout": text,
"stdout_b64": base64, "stderr": text, "plain": bool (Claude: no JSON envelope), "envelope": {fields over Claude's result envelope}, "usd": n, "tokens": "1,234", "refresh": text (written to $CODEX_HOME/auth.json), "exit": n, "sleep": s, "child": bool}}``. Each launch
also writes what it received — ``argv``, ``cwd``, ``HOME``, the prompt files
it was handed — to ``$HOME/fixture-<provider>-<n>.json`` (the reviewer's
provider state home, the one place the profile lets it write), so a guard
can read the launch without the controller recording argv.

Output contract read here (design §5·§9):

* ``evidence.review{sha, tree_hash, verdict, reviewer, angle, provenance{
  provider_path, provider_version, provider_digest, template_digest,
  render_format, managed_hooks_present}}`` — one per reviewer and job;
* ``render.emitted{role: reviewer, delivery: guaranteed, channel: argv}`` —
  the reviewer prompt file under ``<run dir>/render/`` (``render_ref.path``
  relative to ``<common>/agent-flow``);
* ``cost.call{kind: reviewer}`` — pre-recorded ``incomplete`` before the
  spawn, confirmed after it;
* the reviewer's output, kept as ``<run dir>/review/<seq>.txt`` (``seq`` =
  the ``evidence.review`` record it backs).

Nothing here imports the implementation.
"""

from __future__ import annotations

import json
import os
from pathlib import Path

import boundary_helpers as bh
import ledger_fixture as lf
import start_helpers as sh
import verify_helpers as vh

PROVIDERS = ("claude", "codex")

FIXTURE = r'''#!/usr/bin/python3 -I
import base64, json, os, subprocess, sys, time
name = os.path.basename(sys.argv[0])
if sys.argv[1:] == ["--version"]:
    print("fixture-reviewer 1.0.0")
    raise SystemExit(0)
spec = {}
config = os.environ.get("AF_FIXTURE_REVIEW")
if config:
    with open(config) as handle:
        table = json.load(handle)
    spec = table.get(name, table.get("*", {}))
home = os.environ.get("HOME", "")
files = {}
for word in sys.argv[1:]:
    for token in word.split():
        token = token.strip(".,;:")
        if token.startswith("/") and os.path.isfile(token):
            with open(token, "rb") as handle:
                files[token] = handle.read().decode("utf-8", "replace")
seen = {"argv": sys.argv[1:], "cwd": os.getcwd(), "home": home, "files": files,
        "env_keys": sorted(os.environ), "pid": os.getpid()}
codex_home = os.environ.get("CODEX_HOME")
if codex_home:
    seen["codex_home"] = codex_home
    try:
        with open(os.path.join(codex_home, "auth.json")) as handle:
            seen["codex_auth"] = handle.read()
    except OSError:
        seen["codex_auth"] = None
    if spec.get("refresh") is not None:
        with open(os.path.join(codex_home, "auth.json"), "w") as handle:
            handle.write(spec["refresh"])
if spec.get("child"):
    subprocess.Popen(["/bin/sleep", "60"], start_new_session=True)
n = 0
while os.path.exists(os.path.join(home, "fixture-%s-%d.json" % (name, n))):
    n += 1
# Written to a temporary name and renamed: a reader polling while the
# reviewer runs never sees a half-written log.
target = os.path.join(home, "fixture-%s-%d.json" % (name, n))
try:
    with open(target + ".tmp", "w") as handle:
        json.dump(seen, handle)
    os.rename(target + ".tmp", target)
except OSError as error:
    seen["log_error"] = str(error)
if spec.get("exit", 0) < 0:
    sys.stdout.write(spec.get("stdout", ""))
    sys.stdout.flush()
    os.kill(os.getpid(), -spec["exit"])
if spec.get("sleep"):
    sys.stdout.write(spec.get("before", ""))
    sys.stdout.flush()
    time.sleep(spec["sleep"])
raw = (base64.b64decode(spec["stdout_b64"]) if "stdout_b64" in spec
       else spec.get("stdout", "## Review\nLooks right.\n\nverdict: approve\n").encode("utf-8"))
argv = sys.argv[1:]
if "--output-format" in argv and argv[argv.index("--output-format") + 1] == "json" and not spec.get("plain"):
    # Claude's result envelope (design §21 2026-10-29); bytes that are not
    # UTF-8 cannot be a JSON string, so they go out as they are (not JSON).
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        text = None
    if text is not None:
        envelope = {"type": "result", "subtype": "success", "is_error": False, "result": text,
                    "total_cost_usd": spec.get("usd", 0.0123),
                    "usage": {"input_tokens": 10, "cache_creation_input_tokens": 20,
                              "cache_read_input_tokens": 30, "output_tokens": 40},
                    "modelUsage": {spec.get("model", "fixture-model"): {}}}
        envelope.update(spec.get("envelope", {}))
        raw = json.dumps(envelope).encode("utf-8")
sys.stdout.buffer.write(raw)
sys.stdout.flush()
if spec.get("stderr"):
    sys.stderr.write(spec["stderr"])
elif name == "codex":
    sys.stderr.write("codex\ntokens used\n" + spec.get("tokens", "1,234") + "\n")
sys.stderr.flush()
raise SystemExit(spec.get("exit", 0))
'''

PASS_GATE = vh.gate_script("""
import pathlib
ok = pathlib.Path('flag.txt').exists()
junit([('test_flag', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")

SPEC = "# SPEC\n\n- S1: adds a flag (verify: test test_flag)\n"
SECRET_REQUIREMENT = "- S1: the controller never says PINEAPPLE-REQUIREMENT-TEXT (verify: test test_flag)\n"


def fixture_dir(tmp_path: Path) -> Path:
    return tmp_path / "fixture-bin"


def write_fixture(tmp_path: Path, names: tuple[str, ...] = PROVIDERS) -> dict[str, Path]:
    """One fixture executable per provider name (the file name is the provider)."""
    directory = fixture_dir(tmp_path)
    directory.mkdir(parents=True, exist_ok=True)
    out = {}
    for name in names:
        path = directory / name
        # Each provider is its own executable (independence is by executable
        # identity: path, inode and digest — design §32.x PR 12).
        path.write_text(FIXTURE + f"# fixture provider: {name}\n", encoding="utf-8")
        path.chmod(0o755)
        out[name] = path
    return out


def install_args(paths: dict[str, Path]) -> tuple[str, ...]:
    args: list[str] = []
    for name, path in paths.items():
        args += ["--toolchain", f"{name}={path}"]
    return tuple(args)


def profile_yaml(*, reviewers: str | None = None, angles: str | None = None) -> str:
    text = vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])])
    if reviewers:
        text += reviewers
    if angles:
        text += angles
    return text


def setup(af_bin: Path, tmp_path: Path, *, providers: tuple[str, ...] = PROVIDERS, spec: str = SPEC,
          profile: str | None = None, extra_files: dict[str, str] | None = None,
          start_args: tuple[str, ...] = (), plan: dict | None = None) -> tuple[bh.Repo, dict, dict[str, Path]]:
    """Installed leader (fixture providers pinned), fixture profile, started run at its work node."""
    paths = write_fixture(tmp_path, providers)
    files = {"gate.py": PASS_GATE, **(extra_files or {})}
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args(paths))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", profile or profile_yaml())
    spec_path = sh.write(tmp_path / "spec.md", spec)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec_path), *start_args)
    sh.to_work(rp, body["run"], plan, ws=sh.ws_of(body))
    return rp, body, paths


def config(tmp_path: Path, table: dict, name: str = "fixture-review.json") -> dict:
    path = tmp_path / name
    path.write_text(json.dumps(table), encoding="utf-8")
    return {"AF_FIXTURE_REVIEW": str(path)}


def to_review(rp: bh.Repo, body: dict, extra_env: dict | None = None):
    """The worker's green commit; `continue` verifies it and runs the reviewers."""
    sha = vh.work(rp, body, {"flag.txt": "x\n"})
    result = vh.cont(rp, body, extra_env=extra_env)
    return sha, result


def reviews(rp: bh.Repo, body: dict) -> list[dict]:
    return [r for r in vh.records(rp, body) if r["type"] == "evidence.review"]


def reviewer_renders(rp: bh.Repo, body: dict) -> list[dict]:
    return [r["payload"] for r in vh.records(rp, body)
            if r["type"] == "render.emitted" and r["payload"]["role"] == "reviewer"]


def render_text(rp: bh.Repo, emitted: dict) -> str:
    return (rp.common / "agent-flow" / emitted["render_ref"]["path"]).read_text(encoding="utf-8")


def artifact(rp: bh.Repo, body: dict, seq: int) -> Path:
    return lf.run_dir(rp.common, body["run"]) / "review" / f"{seq}.txt"


def launches(rp: bh.Repo, provider: str | None = None) -> list[dict]:
    """What each fixture launch received (from its provider state home).

    A launch log can vanish between the listing and the read: the next
    review job removes an interrupted job's `review-<n>` directory before it
    starts (`af-cli` review.rs). Such a log is not visible any more and is
    skipped, the same as if the listing had come a moment later."""
    root = sh.state_root(rp)
    pattern = f"fixture-{provider}-*.json" if provider else "fixture-*.json"
    found = sorted(root.rglob(pattern), key=lambda p: (p.name.rsplit("-", 1)[0], int(p.stem.rsplit("-", 1)[1])))
    out = []
    for p in found:
        try:
            out.append(json.loads(p.read_text()))
        except FileNotFoundError:
            continue
    return out


def decision(result) -> dict:
    return vh.decision(result)


def landlock_available(af_bin: Path) -> bool:
    import subprocess

    probe = subprocess.run([str(af_bin), "sandbox", "probe"], capture_output=True, text=True,
                           env={"PATH": "/usr/bin:/bin", "HOME": os.environ.get("HOME", "/root")},
                           check=False)
    try:
        return bool(json.loads(probe.stdout).get("available"))
    except (ValueError, AttributeError):
        return False
