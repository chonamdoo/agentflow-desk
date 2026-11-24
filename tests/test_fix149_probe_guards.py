"""Guards for #149 post-PR-2 probe bundle blocks and fail-closed test_closure."""

from __future__ import annotations

import json
from pathlib import Path

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

CONTRACT_GATE = vh.gate_script(
    "import pathlib\n"
    "cases = [('test_other', 'passed')]\n"
    "lib = pathlib.Path('src/lib.txt')\n"
    "text = lib.read_text() if lib.exists() else ''\n"
    "cases.append(('test_answer', 'passed' if 'answer=42' in text else 'failed'))\n"
    "ok = all(o == 'passed' for _, o in cases)\n"
    "junit(cases)\n"
    "raise SystemExit(0 if ok else 1)\n"
)

BUGFIX_GATE = vh.gate_script(
    "import pathlib\n"
    "cases = [('test_other', 'passed')]\n"
    "ok = True\n"
    "if pathlib.Path('tests/test_flag.txt').exists():\n"
    "    ok = pathlib.Path('flag.txt').exists()\n"
    "    cases.append(('test_flag', 'passed' if ok else 'failed'))\n"
    "junit(cases)\n"
    "raise SystemExit(0 if ok else 1)\n"
)

CONTRACT_SPEC = "# SPEC\n\n- S1: the answer stays 42 (verify: test test_answer)\n"
FINDINGS_SPEC = "# SPEC\n\n- S1: explain ANSWER (verify: manual)\n"
HOST = {"CLAUDECODE": "1"}


def _bundle_dir(rp, run: str) -> Path:
    return rp.common / "agent-flow" / "runs" / run / "bundle"


def _enter_probe_node(
    rp,
    run: str,
    target_path: str,
    kill_before: str,
    extra_env: dict | None = None,
) -> None:
    env = {**(extra_env or {}), "AF_TEST_KILL_BEFORE": kill_before}
    killed = sh.cont(rp, run, extra_env=env)
    assert killed.returncode == -9, killed.stdout + killed.stderr
    edges = sh.of_type(rp, run, "edge.taken")
    assert edges and edges[-1]["payload"]["to_path"] == target_path, edges


def _setup_contract(af_bin: Path, tmp_path: Path):
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={
            "gate.py": CONTRACT_GATE,
            "src/lib.txt": "answer=42\n",
            "tests/test_lib.txt": "check answer\n",
        },
        install_args=rh.install_args(paths),
    )
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(tmp_path / "spec.md", CONTRACT_SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec), composition="refactor@1")
    sh.to_work(rp, body["run"], sh.plan_body(), ws=sh.ws_of(body))
    rh.config(tmp_path, {})
    return rp, body


def _setup_bugfix(af_bin: Path, tmp_path: Path):
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": BUGFIX_GATE}, install_args=rh.install_args(paths))
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(tmp_path / "spec.md", rh.SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec), composition="bugfix@1")
    plan = sh.plan_body()
    plan["tasks"][0]["test_first"] = {"kind": "new", "test_ids": ["test_flag"]}
    sh.to_work(rp, body["run"], plan, ws=sh.ws_of(body))
    rh.config(tmp_path, {})
    return rp, body


def _setup_findings(af_bin: Path, tmp_path: Path):
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={"pyproject.toml": "[project]\nname = \"x\"\n", "src/lib.py": "ANSWER = 42\n"},
    )
    spec = sh.write(tmp_path / "spec.md", FINDINGS_SPEC)
    body, _ = sh.ok_start(rp, "--spec", str(spec), composition="figure-out@1", extra_env=HOST)
    sh.commit_spec(rp, sh.ws_of(body))
    first = sh.cont(rp, body["run"], extra_env=HOST)
    assert first.returncode == 0, first.stdout + first.stderr
    ws = sh.ws_of(body)
    sh.write(ws / ".agent-flow" / "findings.md", "# Findings\n\nANSWER is 42.\n")
    rp.git("add", "-f", "--", ".agent-flow/findings.md", cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "report", cwd=ws)
    run = body["run"]
    invocation = ""
    for rec in sh.records(rp, run):
        if rec["type"] == "node.entered":
            invocation = rec["payload"]["invocation"]
        elif rec["type"] == "edge.taken":
            invocation = rec["payload"]["to_invocation"]
    attempt = sh.of_type(rp, run, "attempt.reserved")[-1]["payload"]["attempt"]
    binding = {
        "invocation": invocation,
        "attempt": attempt,
        "spec_rev": 1,
        "plan_rev": None,
        "sha": rp.git("rev-parse", "HEAD", cwd=ws),
    }
    doc = {
        "schema": 1,
        "binding": binding,
        "objective": "survey",
        "non_goals": [],
        "decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": None,
        "open_decisions": [],
    }
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")
    return rp, body


def test_contract_probe_is_blocked_at_active_node_when_composition_copy_is_tampered(af_bin: Path, tmp_path: Path):
    """Entering refactor@1 contract node then tampering bundle/composition.yaml blocks without probing."""
    rp, body = _setup_contract(af_bin, tmp_path)
    vh.work(rp, body, {"src/lib.txt": "answer=42\n# tidy\n"}, "refactor")
    _enter_probe_node(rp, body["run"], "contract", "evidence.verify")
    assert not vh.of_type(rp, body, "evidence.contract")
    assert not vh.of_type(rp, body, "evidence.verify")
    (_bundle_dir(rp, body["run"]) / "composition.yaml").write_text("tampered: true\n", encoding="utf-8")
    res = vh.cont(rp, body)
    assert res.returncode == 2, res.stdout + res.stderr
    assert vh.decision(res) == {"decision": "blocked", "reason": "bundle_invalid"}, res.stdout
    assert not vh.of_type(rp, body, "evidence.contract")
    assert not vh.of_type(rp, body, "evidence.verify")


def test_contract_probe_is_blocked_at_active_node_when_profile_copy_is_tampered(af_bin: Path, tmp_path: Path):
    """Entering refactor@1 contract node then tampering bundle/profile.default.json blocks with zero probe appends."""
    rp, body = _setup_contract(af_bin, tmp_path)
    vh.work(rp, body, {"src/lib.txt": "answer=42\n# tidy\n"}, "refactor")
    _enter_probe_node(rp, body["run"], "contract", "evidence.verify")
    assert not vh.of_type(rp, body, "evidence.contract")
    assert not vh.of_type(rp, body, "evidence.verify")
    (_bundle_dir(rp, body["run"]) / "profile.default.json").write_text('{"tampered": true}\n', encoding="utf-8")
    res = vh.cont(rp, body)
    assert res.returncode == 2, res.stdout + res.stderr
    assert vh.decision(res) == {"decision": "blocked", "reason": "bundle_invalid"}, res.stdout
    assert not vh.of_type(rp, body, "evidence.contract")
    assert not vh.of_type(rp, body, "evidence.verify")


def test_test_first_probe_is_blocked_at_active_node_when_composition_copy_is_tampered(af_bin: Path, tmp_path: Path):
    """Entering bugfix@1 test_first node then tampering bundle/composition.yaml blocks without probing."""
    rp, body = _setup_bugfix(af_bin, tmp_path)
    vh.work(rp, body, {"tests/test_flag.txt": "assert flag.txt\n"}, "red", attest=False)
    vh.work(rp, body, {"flag.txt": "x\n"}, "fix")
    _enter_probe_node(rp, body["run"], "test_first", "evidence.verify")
    assert not vh.of_type(rp, body, "evidence.test_first")
    assert not vh.of_type(rp, body, "evidence.verify")
    (_bundle_dir(rp, body["run"]) / "composition.yaml").write_text("tampered: true\n", encoding="utf-8")
    res = vh.cont(rp, body)
    assert res.returncode == 2, res.stdout + res.stderr
    assert vh.decision(res) == {"decision": "blocked", "reason": "bundle_invalid"}, res.stdout
    assert not vh.of_type(rp, body, "evidence.test_first")
    assert not vh.of_type(rp, body, "evidence.verify")


def test_findings_probe_is_blocked_at_active_node_when_composition_copy_is_tampered(af_bin: Path, tmp_path: Path):
    """Entering figure-out@1 findings node then tampering bundle/composition.yaml blocks without recording findings."""
    rp, body = _setup_findings(af_bin, tmp_path)
    _enter_probe_node(rp, body["run"], "findings", "evidence.findings", extra_env=HOST)
    assert not sh.of_type(rp, body["run"], "evidence.findings")
    (_bundle_dir(rp, body["run"]) / "composition.yaml").write_text("tampered: true\n", encoding="utf-8")
    res = sh.cont(rp, body["run"], extra_env=HOST)
    assert res.returncode == 2, res.stdout + res.stderr
    assert sh.report(res)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}, res.stdout
    assert not sh.of_type(rp, body["run"], "evidence.findings")
