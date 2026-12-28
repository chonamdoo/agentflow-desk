"""Black-box guards for ADR-0007 Option (A) custom v2 YAML phase compositions (`afdesk/5`)."""

from __future__ import annotations

import hashlib
import json
import sys
import uuid
from pathlib import Path

import pytest

import boundary_helpers as bh
import decl_helpers as dh
import graph_helpers as gh
import ledger_fixture as lf
import start_helpers as sh
import verify_helpers as vh

PY = {"pyproject.toml": '[project]\nname = "demo"\nversion = "0.1.0"\n'}

CUSTOM_TWO_PHASE = """id: two-phase
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  design:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/design.md}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: design}
  design:     {exited: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"""

CUSTOM_PROMPT = "# Design phase\nProduce the design notes before coding.\n"


def _repo_with_custom(af_bin: Path, tmp_path: Path, yaml_text: str = CUSTOM_TWO_PHASE, name: str = "two-phase") -> sh.Repo:
    files = dict(PY)
    files[f".agent-flow/compositions/{name}.yaml"] = yaml_text
    files[".agent-flow/compositions/prompts/design.md"] = CUSTOM_PROMPT
    return sh.setup(af_bin, tmp_path, files=files)


def test_custom_v2_yaml_start_pins_definition_and_ignores_disk_drift(af_bin: Path, tmp_path: Path):
    """ADR-0007 / CONTRACTS.md §2.1 & §3.4: custom v2 YAML pins canonical `definition`,
    ignores runtime disk YAML edits, and built-in graphs omit `definition`."""
    rp = _repo_with_custom(af_bin, tmp_path)
    yaml_path = rp.leader / ".agent-flow/compositions/two-phase.yaml"
    checked = json.loads(dh.check(af_bin, "composition", yaml_path).stdout)
    assert checked["ok"] is True, checked

    started, _ = sh.ok_start(rp, composition="two-phase")
    run = started["run"]
    pinned_graph = sh.one(rp, run, "bundle.pinned")["graph"]
    assert pinned_graph["id"] == "two-phase"
    assert pinned_graph["version"] == 1
    assert pinned_graph["digest_source"] == hashlib.sha256(yaml_path.read_bytes()).hexdigest()
    assert pinned_graph["digest_expanded"] == checked["digest_expanded"]
    assert isinstance(pinned_graph.get("definition"), dict)
    assert pinned_graph["definition"]["id"] == "two-phase"
    assert pinned_graph["prompts"]["prompts/design.md"] == hashlib.sha256(CUSTOM_PROMPT.encode()).hexdigest()

    before_status = sh.af(rp, "status", "--run", run)
    assert before_status.returncode == 0, before_status.stdout + before_status.stderr
    before_row = {r["run"]: r for r in sh.report(before_status)["runs"]}[run]

    yaml_path.write_text("id: two-phase\nnot: valid: [yaml\n", encoding="utf-8")
    status = sh.af(rp, "status", "--run", run)
    assert status.returncode == 0, status.stdout + status.stderr
    row = {r["run"]: r for r in sh.report(status)["runs"]}[run]
    assert row["decision"] == before_row["decision"]
    replay = sh.af(rp, "replay", "--run", run)
    assert replay.returncode == 0, replay.stdout + replay.stderr
    assert json.loads(replay.stdout)["verdict"] == "reproduced"

    rp_path = _repo_with_custom(af_bin, tmp_path / "by-path")
    started_path, _ = sh.ok_start(rp_path, composition="./.agent-flow/compositions/two-phase.yaml")
    pinned_path_graph = sh.one(rp_path, started_path["run"], "bundle.pinned")["graph"]
    assert pinned_path_graph["id"] == "two-phase"
    assert isinstance(pinned_path_graph.get("definition"), dict)

    human_start = sh.af(
        rp_path,
        "start",
        "--composition",
        "two-phase",
        "--spec",
        str(sh.spec_file(rp_path)),
        extra_env={"AF_HUMAN_SURFACE": "1"},
    )
    assert human_start.returncode == 0, human_start.stdout + human_start.stderr
    human_run = sh.report(human_start)["run"]
    human_status = sh.af(
        rp_path,
        "status",
        "--run",
        human_run,
        extra_env={"AF_HUMAN_SURFACE": "1"},
    )
    assert human_status.returncode == 0, human_status.stdout + human_status.stderr
    assert sh.status_json(human_status)["run"] == human_run

    rp_builtin = sh.setup(af_bin, tmp_path / "builtin", files=PY)
    started_builtin, _ = sh.ok_start(rp_builtin, composition="core-stage1")
    builtin_graph = sh.one(rp_builtin, started_builtin["run"], "bundle.pinned")["graph"]
    assert "definition" not in builtin_graph


@pytest.mark.parametrize(
    "case,selector,yaml_text,expected_code,secret_probe",
    [
        (
            "v07_forward_cycle",
            "bad-cycle",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-cycle").replace(
                "review:     {approve: spec_check, request-changes: work}",
                "review:     {approve: work, request-changes: work}",
            ),
            "V07",
            None,
        ),
        (
            "v12_ci_watch",
            "bad-ci",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-ci").replace(
                "  spec_check: {kind: spec_check, phase: verifying}\n",
                "  spec_check: {kind: spec_check, phase: verifying}\n  watch:      {kind: ci_watch, phase: verifying}\n",
            ),
            "V12",
            None,
        ),
        (
            "v14_rounds_max",
            "bad-rounds",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-rounds").replace(
                "rounds_max: 2",
                "rounds_max: 11",
            ),
            "V14",
            None,
        ),
        (
            "v21_reserved_prompt_ref",
            "bad-prompt",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-prompt").replace(
                "prompts/design.md",
                "af-judge-rules.json",
            ),
            "V21",
            None,
        ),
        (
            "v21_structural_two_specs",
            "bad-specs",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-specs")
            .replace(
                "  spec:       {kind: spec, phase: spec_pending}\n",
                "  spec:       {kind: spec, phase: spec_pending}\n  spec2:      {kind: spec, phase: spec_pending}\n",
            )
            .replace(
                "  spec:       {baselined: plan}",
                "  spec:       {baselined: spec2}\n  spec2:      {baselined: plan}",
            ),
            "V21",
            None,
        ),
        (
            "builtin_id_spoof",
            ".agent-flow/compositions/spoof.yaml",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: core-stage1"),
            "V01",
            None,
        ),
        (
            "secret_in_phase",
            "bad-secret",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-secret").replace(
                "phase: executing",
                "phase: " + "sk-ant-" + "api03-" + "AAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                1,
            ),
            None,
            "sk-ant-" + "api03-" + "AAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ),
        (
            "prompt_ref_bundle_collision",
            "bad-collide",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-collide").replace(
                "prompts/design.md",
                "composition.yaml",
            ),
            "V01",
            None,
        ),
        (
            "unsupported_requires_profile",
            "bad-req-prof",
            "requires_profile: {gates: [test]}\n"
            + CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-req-prof"),
            "V01",
            None,
        ),
        (
            "unsupported_node_skills",
            "bad-skills",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-skills").replace(
                "prompt_ref: prompts/design.md}",
                "prompt_ref: prompts/design.md, skills: [foo]}",
            ),
            "V01",
            None,
        ),
        (
            "verify_error_to_work",
            "bad-verify-err",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-verify-err").replace(
                "verify:     {green: review, fail: work, error: '@blocked'}",
                "verify:     {green: review, fail: work, error: work}",
            ),
            "V10",
            None,
        ),
        (
            "workspace_not_a_string",
            "bad-workspace",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-workspace").replace(
                "workspace: integration",
                "workspace: [task]",
                1,
            ),
            "V01",
            None,
        ),
        (
            "prompt_ref_not_a_string",
            "bad-prompt-type",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-prompt-type").replace(
                "prompt_ref: prompts/design.md",
                "prompt_ref: [af-judge-rules.json]",
            ),
            "V01",
            None,
        ),
        (
            "max_tasks_not_an_integer",
            "bad-tasks",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-tasks").replace(
                "max_tasks: 1",
                "max_tasks: '1'",
            ),
            "V01",
            None,
        ),
        (
            "min_approvals_not_an_integer",
            "bad-approvals",
            CUSTOM_TWO_PHASE.replace("id: two-phase", "id: bad-approvals").replace(
                "min_approvals: 2",
                "min_approvals: '1'",
            ),
            "V01",
            None,
        ),
        (
            "path_traversal",
            "../outside.yaml",
            CUSTOM_TWO_PHASE,
            None,
            None,
        ),
        (
            "non_leading_dot_path",
            ".agent-flow/./compositions/two-phase.yaml",
            CUSTOM_TWO_PHASE,
            None,
            None,
        ),
        (
            "flag_injection",
            "-flag",
            CUSTOM_TWO_PHASE,
            None,
            None,
        ),
    ],
)
def test_custom_v2_yaml_step0_refuses_invalid_before_writing_anything(
    af_bin: Path,
    tmp_path: Path,
    case: str,
    selector: str,
    yaml_text: str,
    expected_code: str | None,
    secret_probe: str | None,
):
    """CONTRACTS.md §3.4 & §11: V07/V12/V14/V21, secrets, unsupported fields, collisions,
    and unsafe selectors fail at Step 0 with exit 2 `composition_invalid` and zero writes."""
    if selector.endswith("/spoof.yaml"):
        file_name = "spoof"
    elif "/" in selector or selector.startswith("-"):
        file_name = "two-phase"
    else:
        file_name = selector
    rp = _repo_with_custom(af_bin, tmp_path / case, yaml_text=yaml_text, name=file_name)
    before = sh.residue(rp)
    req_id = "01950000-0000-7000-8000-000000000001"
    res = sh.start(
        rp,
        "--request-id",
        req_id,
        "--origin",
        "card:custom-invalid",
        composition=selector,
    )
    assert res.returncode == 2, res.stdout + res.stderr
    assert res.stderr.splitlines()[0].startswith("af: composition_invalid:"), res.stderr
    body = sh.report(res)
    assert body["refused"] == "composition_invalid", body
    if expected_code is not None:
        assert any(e["code"] == expected_code for e in body.get("errors", [])), body
    if secret_probe is not None:
        assert secret_probe not in res.stdout
        assert secret_probe not in res.stderr
    assert sh.residue(rp) == before
    assert not (rp.common / "agent-flow" / "control.jsonl").exists()

    if expected_code is not None or secret_probe is not None:
        checked = dh.check(af_bin, "composition", rp.leader / f".agent-flow/compositions/{file_name}.yaml")
        assert checked.returncode == 2, checked.stdout + checked.stderr
        if expected_code is not None:
            assert json.loads(checked.stdout)["errors"] == body["errors"], checked.stdout
        if secret_probe is not None:
            assert secret_probe not in checked.stdout + checked.stderr


@pytest.mark.parametrize("composition", ["core-stage1", "bugfix", "refactor"])
def test_policy_round_limit_above_ten_still_starts_builtin_compositions(
    af_bin: Path, tmp_path: Path, composition: str
):
    """CONTRACTS.md §3.4: the resolved `rounds_max <= 10` rule belongs to custom compositions; a team whose
    `review_rounds_max` is 11 keeps starting the built-in graphs."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\npolicy_envelope:\n  review_rounds_max: 11\n")
    started, _ = sh.ok_start(rp, composition=composition)
    assert sh.one(rp, started["run"], "policy.pinned")["review_rounds_max"] == 11


def test_custom_yaml_at_the_repository_root_pins_the_prompt_next_to_it(af_bin: Path, tmp_path: Path):
    """The composition's own directory is searched first, the repository root included."""
    root_prompt = "# Root design\nRead the root prompt.\n"
    files = {**PY, "two-phase.yaml": CUSTOM_TWO_PHASE, "prompts/design.md": root_prompt,
             ".agent-flow/compositions/prompts/design.md": CUSTOM_PROMPT}
    rp = sh.setup(af_bin, tmp_path, files=files)
    started, _ = sh.ok_start(rp, composition="./two-phase.yaml")
    pinned = sh.one(rp, started["run"], "bundle.pinned")["graph"]["prompts"]
    assert pinned["prompts/design.md"] == hashlib.sha256(root_prompt.encode()).hexdigest()


HOST_ENVIRONMENTS = {
    "no-marker": {},
    "claude": {"CLAUDECODE": "1"},
    "codex": {"CODEX_THREAD_ID": "thread-1"},
    "generic": {"AF_HOST_SESSION": "session-1"},
    "first-seen": {"FIRST_SEEN_HOST_SESSION": "session-1"},
}
HOST_INSTALLS = {
    "claude": (),
    "codex": ("--hosts", "codex"),
    "omp": ("--hosts", "omp"),
    "pi": ("--hosts", "pi"),
    "agy": ("--hosts", "agy"),
    "generic": ("--hosts", "none"),
}


def _walk_to_design(af_bin: Path, tmp_path: Path, environment: dict, install_args: tuple[str, ...] = ()) -> dict:
    files = {**PY, ".agent-flow/compositions/two-phase.yaml": CUSTOM_TWO_PHASE,
             ".agent-flow/compositions/prompts/design.md": CUSTOM_PROMPT}
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args)
    started, _ = sh.ok_start(
        rp, "--spec", str(sh.spec_file(rp)), composition="two-phase", extra_env=environment)
    run = started["run"]
    phases = []
    for step in ("spec", "plan"):
        if step == "spec":
            sh.commit_spec(rp, sh.ws_of(started))
        else:
            submitted = sh.submit_plan(rp, run, extra_env=environment)
            assert submitted.returncode == 0, submitted.stdout + submitted.stderr
        moved = sh.cont(rp, run, extra_env=environment)
        assert moved.returncode == 0, moved.stdout + moved.stderr
        status = sh.af(rp, "status", "--run", run, extra_env=environment)
        assert status.returncode == 0, status.stdout + status.stderr
        phases.append((sh.report(moved)["decision"], sh.status_json(status)["current_phase"]))
    graph = sh.one(rp, run, "bundle.pinned")["graph"]
    return {
        "graph": {key: graph[key] for key in ("id", "digest_expanded", "definition", "prompts")},
        "phases": phases,
        "path": [r["payload"]["to_path"] for r in sh.of_type(rp, run, "edge.taken")],
    }


def test_custom_composition_runs_the_same_in_every_host_and_a_first_seen_one(af_bin: Path, tmp_path: Path):
    """The pinned graph, the Decisions and the phases never depend on which host calls `af` or was installed."""
    walks = {
        name: _walk_to_design(af_bin, tmp_path / f"session-{name}", environment)
        for name, environment in HOST_ENVIRONMENTS.items()
    }
    walks |= {
        f"installed-{name}": _walk_to_design(af_bin, tmp_path / f"installed-{name}", {}, install_args)
        for name, install_args in HOST_INSTALLS.items()
    }
    expected = walks["first-seen"]
    assert expected["path"] == ["plan", "design"], expected
    assert [phase for _, phase in expected["phases"]] == ["planned", "executing"], expected
    for name, walk in walks.items():
        assert walk == expected, name


def test_renamed_verify_node_runs_again_after_an_environment_error(af_bin: Path, tmp_path: Path):
    """Design §6 `graph_declared{node, key}`: `continue` re-runs an observing kind, whatever the node is called."""
    renamed = (
        CUSTOM_TWO_PHASE.replace("id: two-phase", "id: renamed-verify")
        .replace("  design:     {kind: agent_step, phase: executing, workspace: integration, "
                 "prompt_ref: prompts/design.md}\n", "")
        .replace("  plan:       {validated: design}\n  design:     {exited: work}\n",
                 "  plan:       {validated: work}\n")
        .replace("  verify:     {kind", "  check_build: {kind")
        .replace("  verify:     {green", "  check_build: {green")
        .replace("{exited: verify}", "{exited: check_build}")
    )
    assert "verify:" not in renamed and "design" not in renamed
    shared = Path("/dev/shm")
    marker = (shared if shared.is_dir() else tmp_path) / f"af-renamed-{uuid.uuid4().hex}"
    gate = vh.gate_script(f"""
import pathlib, time
if pathlib.Path({str(marker)!r}).exists():
    time.sleep(30)
junit([('test_ok', 'passed')])
""")
    profile = vh.profile_yaml([vh.gate("test", ["python3", "gate.py"], timeout_s=1, network="required")], judge_inputs=["gate.py"])
    marker.write_text("environment is slow\n", encoding="utf-8")
    clt = Path("/Library/Developer/CommandLineTools/usr/bin/python3")
    pin = ("--toolchain", f"python={clt}") if sys.platform == "darwin" and clt.exists() else ()
    try:
        rp = sh.setup(af_bin, tmp_path, files={
            "gate.py": gate, ".agent-flow/compositions/renamed-verify.yaml": renamed}, install_args=pin)
        sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", profile)
        body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)),
                              composition="renamed-verify")
        sh.to_work(rp, body["run"], ws=sh.ws_of(body))
        vh.work(rp, body, {"a.txt": "a\n"})
        blocked = {"decision": "blocked", "reason": "graph_declared", "node": "check_build", "key": "error"}
        assert vh.decision(vh.cont(rp, body)) == blocked
        marker.unlink()
        resumed = vh.cont(rp, body)
        assert vh.results(rp, body)[-1]["payload"]["result"] == "green", resumed.stdout + resumed.stderr
        assert vh.decision(resumed) == {"decision": "blocked", "reason": "review_unavailable"}
        assert vh.consuming(rp, body) == []
    finally:
        marker.unlink(missing_ok=True)


def test_custom_v2_yaml_team_pin_conflict_and_policy_rounds_max_cap(af_bin: Path, tmp_path: Path):
    """ADR-0007 review guards: team composition pin rejects custom compositions,
    and policy-referenced rounds_max > 10 fails V14 at Step 0."""
    rp_pin = _repo_with_custom(af_bin, tmp_path / "team-pin")
    (rp_pin.leader / ".agent-flow" / "team.yaml").write_text(
        "schema: 1\ncomposition: {id: core-stage1, version: 1}\n", encoding="utf-8"
    )
    res_pin = sh.start(rp_pin, composition="two-phase")
    assert res_pin.returncode == 2, res_pin.stdout + res_pin.stderr
    assert sh.report(res_pin)["refused"] == "composition_conflicts_team_pin"

    policy_yaml = CUSTOM_TWO_PHASE.replace("rounds_max: 2", "rounds_max: policy.review_rounds_max")
    rp_cap = _repo_with_custom(af_bin, tmp_path / "policy-cap", yaml_text=policy_yaml)
    (rp_cap.leader / ".agent-flow" / "team.yaml").write_text(
        "schema: 1\npolicy_envelope:\n  review_rounds_max: 11\n", encoding="utf-8"
    )
    res_cap = sh.start(rp_cap, composition="two-phase")
    assert res_cap.returncode == 2, res_cap.stdout + res_cap.stderr
    body_cap = sh.report(res_cap)
    assert body_cap["refused"] == "composition_invalid", body_cap
    assert any(e["code"] == "V14" for e in body_cap.get("errors", [])), body_cap


def test_custom_v2_yaml_sequential_agent_steps_and_current_phase(af_bin: Path, tmp_path: Path):
    """ADR-0007 review guards: custom node pinned `phase` drives `status_json.current_phase`,
    and a second `agent_step` (`work`) never auto-exits on the first step's (`design`) commit."""
    rp = _repo_with_custom(af_bin, tmp_path)
    started, _ = sh.ok_start(
        rp,
        "--spec",
        str(sh.spec_file(rp)),
        composition="two-phase",
    )
    real_run, ws = started["run"], sh.ws_of(started)
    sh.commit_spec(rp, ws)
    assert sh.cont(rp, real_run).returncode == 0
    assert sh.status_json(sh.af(rp, "status", "--run", real_run))["current_phase"] == "planned"
    assert sh.submit_plan(rp, real_run).returncode == 0
    assert sh.cont(rp, real_run).returncode == 0
    design_real = sh.af(rp, "status", "--run", real_run)
    assert design_real.returncode == 0, design_real.stdout + design_real.stderr
    assert sh.status_json(design_real)["current_phase"] == "executing"
    bundle_pin = sh.one(rp, real_run, "bundle.pinned")

    repo_seq = gh.repo(af_bin, tmp_path / "seq")
    custom_bundle = json.loads(json.dumps(lf.bundle_pinned()))
    custom_bundle["payload"]["graph"]["id"] = "two-phase"
    custom_bundle["payload"]["graph"]["version"] = 1
    custom_bundle["payload"]["graph"]["digest_expanded"] = bundle_pin["graph"]["digest_expanded"]
    custom_bundle["payload"]["graph"]["definition"] = bundle_pin["graph"]["definition"]

    base_records = [
        lf.run_created(),
        lf.policy_pinned(),
        custom_bundle,
        lf.node_entered("i1", "spec", "spec"),
        lf.spec_baselined(),
        lf.edge_taken("i1", "baselined", "plan", "i2"),
        lf.plan_validated(),
        lf.edge_taken("i2", "validated", "design", "i3"),
        lf.attempt_reserved("t1", 1, cause="initial"),
    ]
    run = gh.Run(af_bin, repo_seq, 1, base_records)
    design_status = sh.ih.run(af_bin, "status", "--run", run.run, cwd=repo_seq, home=rp.home)
    assert design_status.returncode == 0, design_status.stdout + design_status.stderr
    assert sh.report(design_status)["runs"][0]["phase"] == "executing"

    run.add(gh.tree("b" * 40))
    assert run.decision() == {"decision": "render"}
    assert run.edges()[-1]["to_path"] == "work"
    assert run.decision() == {"decision": "render"}

    work_status = sh.ih.run(af_bin, "status", "--run", run.run, cwd=repo_seq, home=rp.home)
    assert work_status.returncode == 0, work_status.stdout + work_status.stderr
    assert sh.report(work_status)["runs"][0]["phase"] == "executing"


def test_custom_v2_yaml_rework_cap_and_tampered_definition_block(af_bin: Path, tmp_path: Path):
    """Model 14 I3/I4: custom composition enforces V14 `rounds_max` -> `rework_cap`
    and rejects tampered `bundle.pinned.graph.definition` with `bundle_invalid`."""
    rp = _repo_with_custom(af_bin, tmp_path)
    started, _ = sh.ok_start(
        rp,
        "--spec",
        str(sh.spec_file(rp)),
        composition="two-phase",
    )
    run_id = started["run"]
    ws = sh.ws_of(started)

    pinned_records = sh.records(rp, run_id)
    bundle_pin = sh.one(rp, run_id, "bundle.pinned")
    tampered_bundle = json.loads(json.dumps(bundle_pin))
    tampered_bundle["graph"]["definition"]["entry"] = "work"

    stripped = [
        {k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
        for r in pinned_records
    ]
    for rec in stripped:
        if rec["type"] == "bundle.pinned":
            rec["payload"] = tampered_bundle
    lf.write_run(rp.common, run_id, stripped)

    cont = sh.af(rp, "continue", "--run", run_id, cwd=ws)
    assert cont.returncode == 2, cont.stdout + cont.stderr
    assert sh.report(cont)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}
    replay = sh.af(rp, "replay", "--run", run_id)
    assert json.loads(replay.stdout)["final"] == {"decision": "blocked", "reason": "bundle_invalid"}

    repo_cap = gh.repo(af_bin, tmp_path / "cap")
    custom_bundle = dict(lf.bundle_pinned())
    custom_bundle = json.loads(json.dumps(custom_bundle))
    custom_bundle["payload"]["graph"]["id"] = "two-phase"
    custom_bundle["payload"]["graph"]["version"] = 1
    custom_bundle["payload"]["graph"]["digest_expanded"] = bundle_pin["graph"]["digest_expanded"]
    custom_bundle["payload"]["graph"]["definition"] = bundle_pin["graph"]["definition"]

    base_records = [
        lf.run_created(),
        lf.policy_pinned(),
        custom_bundle,
        lf.node_entered("i1", "spec", "spec"),
        lf.spec_baselined(),
        lf.edge_taken("i1", "baselined", "plan", "i2"),
        lf.plan_validated(),
        lf.edge_taken("i2", "validated", "design", "i3"),
        gh.tree(lf.SHA_A),
        lf.edge_taken("i3", "exited", "work", "i4"),
        lf.attempt_reserved("t1", 1, cause="initial"),
    ]
    run = gh.Run(af_bin, repo_cap, 1, base_records)
    shas = [f"{i:x}" * 40 for i in range(1, 5)]
    for round_no, sha in enumerate(shas[:2], start=1):
        frm, to = run.active(), run.next_invocation()
        run.add(gh.tree(sha), lf.edge_taken(frm, "exited", "verify", to), gh.verify(sha, "fail"))
        assert run.decision() == {"decision": "render"}, f"round {round_no}"
        assert run.edges()[-1]["round"] == round_no
    frm, to = run.active(), run.next_invocation()
    run.add(gh.tree(shas[2]), lf.edge_taken(frm, "exited", "verify", to), gh.verify(shas[2], "fail"))
    assert run.decision() == {"decision": "blocked", "reason": "rework_cap"}


def test_old_kit_lacking_afdesk5_refuses_custom_while_allowing_builtin(af_bin: Path, tmp_path: Path):
    """CONTRACTS.md §14 & §25.4: kit lacking `afdesk/5` refuses custom compositions
    with exit 78 (`kit_too_old` / `kit_upgrade_blocked`), rejects malformed selectors
    with exit 2 before kit checks, blocks relay verbs on custom runs, and keeps built-ins compatible."""
    rp = _repo_with_custom(af_bin, tmp_path)
    custom_started, _ = sh.ok_start(rp, composition="two-phase")
    custom_run = custom_started["run"]
    assert sh.af(rp, "abort", "--run", custom_run).returncode == 0

    kit_json = rp.common / "agent-flow" / "kit" / "kit.json"
    record = json.loads(kit_json.read_text(encoding="utf-8"))
    assert "afdesk/5" in record["kit"]["capabilities"]

    record["kit"]["capabilities"] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"]
    kit_json.write_text(json.dumps(record), encoding="utf-8")

    for bad_sel in ("-flag-injection", "../escape.yaml"):
        bad = sh.start(rp, composition=bad_sel)
        assert bad.returncode == 2, bad.stdout + bad.stderr
        assert "composition_invalid" in bad.stderr, bad.stderr

    installed_af = Path(record["binary"]["path"])
    direct = sh.af(
        rp,
        "start",
        "--composition",
        "two-phase",
        "--spec",
        str(sh.spec_file(rp)),
        binary=installed_af,
    )
    assert direct.returncode == 78, direct.stdout + direct.stderr
    assert direct.stderr.splitlines()[0].startswith("af: kit_too_old:"), direct.stderr

    for command in (
        ("decl", "stacks"),
        ("composition", "list", "--routing"),
        ("skill", "list"),
        ("stack", "list"),
        ("plan", "schema"),
    ):
        targetless = sh.af(rp, *command)
        assert targetless.returncode == 0, (command, targetless.stdout, targetless.stderr)
    hook = bh.guard(rp, bh.pre_bash("ls", rp.leader))
    assert "kit_too_old" not in hook.stderr and "afdesk/5" not in hook.stderr, hook.stderr

    builtin_started, _ = sh.ok_start(rp, composition="core-stage1")
    builtin_run = builtin_started["run"]
    assert "definition" not in sh.one(rp, builtin_run, "bundle.pinned")["graph"]

    blocked_upgrade = sh.start(rp, composition="two-phase")
    assert blocked_upgrade.returncode == 78, blocked_upgrade.stdout + blocked_upgrade.stderr
    assert "kit_upgrade_blocked" in blocked_upgrade.stderr, blocked_upgrade.stderr

    replay_custom = sh.af(rp, "replay", "--run", custom_run)
    assert replay_custom.returncode == 78, replay_custom.stdout + replay_custom.stderr
    assert "kit_too_old" in replay_custom.stderr, replay_custom.stderr

    bare_status = sh.af(rp, "status")
    assert bare_status.returncode == 78, bare_status.stdout + bare_status.stderr
    assert "kit_too_old" in bare_status.stderr, bare_status.stderr

    replay_builtin = sh.af(rp, "replay", "--run", builtin_run)
    assert replay_builtin.returncode == 0, replay_builtin.stdout + replay_builtin.stderr


def test_managed_custom_start_needs_both_marks_and_upgrades_an_idle_kit(af_bin: Path, tmp_path: Path):
    """CONTRACTS.md §14 & §53.4: capabilities are a set, so a kit with `afdesk/10` but no `afdesk/5`
    is upgraded before a managed custom start, and an unfinished run blocks that upgrade."""
    rp = _repo_with_custom(af_bin, tmp_path)
    builtin_started, _ = sh.ok_start(rp, composition="core-stage1")
    kit_json = rp.common / "agent-flow" / "kit" / "kit.json"
    record = json.loads(kit_json.read_text(encoding="utf-8"))
    partial = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/10"]
    record["kit"]["capabilities"] = partial
    kit_json.write_text(json.dumps(record), encoding="utf-8")

    managed = ("--managed", "--provider", "codex")
    blocked = sh.start(rp, *managed, composition="two-phase", binary=af_bin)
    assert blocked.returncode == 78, blocked.stdout + blocked.stderr
    assert "kit_upgrade_blocked" in blocked.stderr, blocked.stderr
    assert json.loads(kit_json.read_text(encoding="utf-8"))["kit"]["capabilities"] == partial

    assert sh.af(rp, "abort", "--run", builtin_started["run"]).returncode == 0
    started, _ = sh.ok_start(rp, *managed, composition="two-phase", binary=af_bin)
    upgraded = json.loads(kit_json.read_text(encoding="utf-8"))["kit"]["capabilities"]
    assert {"afdesk/5", "afdesk/10"} <= set(upgraded), upgraded
    assert sh.one(rp, started["run"], "run.created")["worker"]["path"] == "attached"


def test_custom_composition_blocks_worker_self_approval(af_bin: Path, tmp_path: Path):
    """Model 14 I5 & CONTRACTS.md §5.3: worker leaf / non-human principal cannot
    obtain approval actions or self-approve on a custom composition."""
    rp = _repo_with_custom(af_bin, tmp_path)
    started, _ = sh.ok_start(
        rp,
        "--spec",
        str(sh.spec_file(rp)),
        composition="two-phase",
    )
    run, ws = started["run"], sh.ws_of(started)
    (rp.leader / "README.md").write_text("leader drift\n", encoding="utf-8")

    host_env = {"CLAUDECODE": "1"}
    drifted = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=host_env)
    assert drifted.returncode == 2, drifted.stdout + drifted.stderr
    token = sh.lines(drifted)["approval_command"].rsplit(" ", 1)[1]

    worker_board = sh.af(
        rp,
        "status",
        "--board",
        "--run",
        run,
        extra_env={"AF_SCOPE_LEAF": "worker-1"},
    )
    assert worker_board.returncode == 0, worker_board.stdout + worker_board.stderr
    assert json.loads(worker_board.stdout)["runs"][0]["actions"] == []

    ci_approve = sh.af(
        rp,
        "continue",
        "--run",
        run,
        "--approve",
        token,
        cwd=ws,
        extra_env={"CI": "true"},
    )
    assert ci_approve.returncode == 2, ci_approve.stdout + ci_approve.stderr
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")

    leaf_approve = sh.af(
        rp,
        "continue",
        "--run",
        run,
        "--approve",
        token,
        cwd=ws,
        extra_env={"AF_SCOPE_LEAF": "worker-1"},
    )
    assert leaf_approve.returncode == 2, leaf_approve.stdout + leaf_approve.stderr
    assert not sh.of_type(rp, run, "approval.leader_drift_ack")


CUSTOM_REPORT = """id: my-doc-flow
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec, phase: spec_pending}
  draft:    {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  findings: {kind: findings, phase: verifying, doc_gates: true}
  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}
  done:     {kind: done, disposition: report}
routes:
  spec:     {baselined: draft}
  draft:    {exited: findings}
  findings: {bound: decide, unbound: draft}
  decide:   {approve: done, reject: draft, skipped: '@blocked'}
"""

REPORT_FINDINGS_PATH = ".agent-flow/findings.md"
REPORT_SPEC = "# SPEC\n\n- S1: document the module behavior (verify: manual)\n- S2: include constraints (verify: manual)\n"
REPORT_GOOD = "# Report\n\nAddresses S1 and S2 completely.\n"
REPORT_BAD_TODO = "# Report\n\nAddresses S1 and S2. TODO: finish later.\n"
REPORT_MISSING_SPEC = "# Report\n\nAddresses S1 only.\n"


def _attest_report(rp: sh.Repo, run: str, ws: Path) -> None:
    invocation = ""
    for r in sh.records(rp, run):
        if r["type"] == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r["type"] == "edge.taken":
            invocation = r["payload"]["to_invocation"]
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
        "objective": "report",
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


def _commit_report(rp: sh.Repo, run: str, ws: Path, files: dict[str, str], msg: str) -> None:
    for rel, text in files.items():
        path = ws / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        rp.git("add", "-f", "--", rel, cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", msg, cwd=ws)
    _attest_report(rp, run, ws)


def _approval_token(command: str) -> str:
    assert "--approve " in command, command
    return command.rsplit(" ", 1)[1]


def test_custom_report_workflow_end_to_end_doc_gates_and_disk_drift(af_bin: Path, tmp_path: Path):
    """#2874 / afdesk/12: custom disposition:report workflow passes decl check, enforces doc_gates
    under a renamed id, ignores disk YAML edits after start, and finishes with
    run.done{disposition: report} on human approval without changing leader HEAD."""
    rp = _repo_with_custom(af_bin, tmp_path, yaml_text=CUSTOM_REPORT, name="my-doc-flow")
    leader_head_before = rp.git("rev-parse", "HEAD", cwd=rp.leader)
    yaml_path = rp.leader / ".agent-flow/compositions/my-doc-flow.yaml"
    checked = json.loads(dh.check(af_bin, "composition", yaml_path).stdout)
    assert checked["ok"] is True, checked

    spec = sh.write(tmp_path / "spec.md", REPORT_SPEC)
    started, _ = sh.ok_start(rp, "--spec", str(spec), composition="my-doc-flow")
    run, ws = started["run"], sh.ws_of(started)
    sh.commit_spec(rp, ws)
    host_env = {"CLAUDECODE": "1"}

    first = sh.cont(rp, run, extra_env=host_env)
    assert first.returncode == 0, first.stdout + first.stderr
    assert sh.report(first)["decision"] == {"decision": "render"}

    # Mutating the YAML on disk after start must not affect status or replay.
    original_yaml = yaml_path.read_text(encoding="utf-8")
    yaml_path.write_text("id: my-doc-flow\nbroken: [yaml\n", encoding="utf-8")
    status_after = sh.af(rp, "status", "--run", run)
    assert status_after.returncode == 0, status_after.stdout + status_after.stderr
    replay = sh.af(rp, "replay", "--run", run)
    assert replay.returncode == 0, replay.stdout + replay.stderr
    assert json.loads(replay.stdout)["verdict"] == "reproduced"
    yaml_path.write_text(original_yaml, encoding="utf-8")

    # Unresolved TODO placeholder fails doc_gates under the renamed id.
    _commit_report(rp, run, ws, {REPORT_FINDINGS_PATH: REPORT_BAD_TODO}, "bad todo")
    todo_res = sh.cont(rp, run, extra_env=host_env)
    assert todo_res.returncode == 0, todo_res.stdout + todo_res.stderr
    assert "unresolved_placeholder" in sh.of_type(rp, run, "evidence.findings")[-1]["payload"]["unbound"]

    # Missing spec id S2 fails doc_gates under the renamed id.
    _commit_report(rp, run, ws, {REPORT_FINDINGS_PATH: REPORT_MISSING_SPEC}, "missing s2")
    miss_res = sh.cont(rp, run, extra_env=host_env)
    assert miss_res.returncode == 0, miss_res.stdout + miss_res.stderr
    assert "spec_missing" in sh.of_type(rp, run, "evidence.findings")[-1]["payload"]["unbound"]

    # Clean report with all spec IDs binds and waits for human approval; editing code after would fail.
    _commit_report(rp, run, ws, {REPORT_FINDINGS_PATH: REPORT_GOOD}, "good report")
    waiting = sh.cont(rp, run, extra_env=host_env)
    assert waiting.returncode == 0, waiting.stdout + waiting.stderr
    assert sh.report(waiting)["decision"] == {"decision": "wait", "on": "user_decision_pending"}
    token = _approval_token(sh.lines(waiting)["approval_command"])

    approved = sh.af(rp, "continue", "--worktree", f"int-{run}", "--approve", token, extra_env=host_env)
    assert approved.returncode == 0, approved.stdout + approved.stderr
    done_records = sh.of_type(rp, run, "run.done")
    assert len(done_records) == 1
    assert done_records[0]["payload"]["disposition"] == "report"
    assert rp.git("rev-parse", "HEAD", cwd=rp.leader) == leader_head_before


def test_custom_report_workflow_code_changed_and_reject_rounds_max(af_bin: Path, tmp_path: Path):
    """#2874 / afdesk/12: code changes fail findings with code_changed; human rejection loops
    back to the report node and stops once rounds_max is exhausted."""
    rp = _repo_with_custom(af_bin, tmp_path, yaml_text=CUSTOM_REPORT, name="my-doc-flow")
    spec = sh.write(tmp_path / "spec.md", REPORT_SPEC)
    started, _ = sh.ok_start(rp, "--spec", str(spec), composition="my-doc-flow")
    run, ws = started["run"], sh.ws_of(started)
    sh.commit_spec(rp, ws)
    host_env = {"CLAUDECODE": "1"}
    assert sh.cont(rp, run, extra_env=host_env).returncode == 0

    _commit_report(rp, run, ws, {REPORT_FINDINGS_PATH: REPORT_GOOD, "src/code.py": "x = 1\n"}, "touch code")
    code_res = sh.cont(rp, run, extra_env=host_env)
    assert code_res.returncode == 0, code_res.stdout + code_res.stderr
    assert "code_changed" in sh.of_type(rp, run, "evidence.findings")[-1]["payload"]["unbound"]

    rp2 = _repo_with_custom(af_bin, tmp_path / "reject", yaml_text=CUSTOM_REPORT, name="my-doc-flow")
    spec2 = sh.write(tmp_path / "spec2.md", REPORT_SPEC)
    started2, _ = sh.ok_start(rp2, "--spec", str(spec2), composition="my-doc-flow")
    run2, ws2 = started2["run"], sh.ws_of(started2)
    sh.commit_spec(rp2, ws2)
    assert sh.cont(rp2, run2, extra_env=host_env).returncode == 0

    # rounds_max is 2: first two rejects loop back to draft; third reject hits rework_cap.
    _commit_report(rp2, run2, ws2, {REPORT_FINDINGS_PATH: REPORT_GOOD}, "r1")
    w1 = sh.cont(rp2, run2, extra_env=host_env)
    assert sh.report(w1)["decision"] == {"decision": "wait", "on": "user_decision_pending"}
    t1 = _approval_token(sh.lines(w1)["approval_command"])
    rej1 = sh.af(rp2, "continue", "--worktree", f"int-{run2}", "--reject", t1, "--text", "needs detail", extra_env=host_env)
    assert rej1.returncode == 0, rej1.stdout + rej1.stderr
    assert sh.report(rej1)["decision"] == {"decision": "render"}

    _commit_report(rp2, run2, ws2, {REPORT_FINDINGS_PATH: REPORT_GOOD + "\nMore detail.\n"}, "r2")
    w2 = sh.cont(rp2, run2, extra_env=host_env)
    assert sh.report(w2)["decision"] == {"decision": "wait", "on": "user_decision_pending"}
    t2 = _approval_token(sh.lines(w2)["approval_command"])
    rej2 = sh.af(rp2, "continue", "--worktree", f"int-{run2}", "--reject", t2, "--text", "still short", extra_env=host_env)
    assert rej2.returncode == 0, rej2.stdout + rej2.stderr
    assert sh.report(rej2)["decision"] == {"decision": "render"}

    _commit_report(rp2, run2, ws2, {REPORT_FINDINGS_PATH: REPORT_GOOD + "\nFinal.\n"}, "r3")
    w3 = sh.cont(rp2, run2, extra_env=host_env)
    assert sh.report(w3)["decision"] == {"decision": "wait", "on": "user_decision_pending"}
    t3 = _approval_token(sh.lines(w3)["approval_command"])
    rej3 = sh.af(rp2, "continue", "--worktree", f"int-{run2}", "--reject", t3, "--text", "cap hit", extra_env=host_env)
    assert rej3.returncode == 2, rej3.stdout + rej3.stderr
    assert sh.report(rej3)["decision"]["decision"] == "blocked"
    assert sh.report(rej3)["decision"]["reason"] == "rework_cap"


def test_custom_report_requires_afdesk12_while_pr_runs_on_afdesk5(af_bin: Path, tmp_path: Path):
    """#2874 / afdesk/12: a kit advertising only afdesk/1..5 refuses custom disposition:report
    with exit 78 (kit_upgrade_blocked when upgrade is blocked by an active run), while custom
    disposition:pr still starts on afdesk/5 without upgrading."""
    rp = _repo_with_custom(af_bin, tmp_path / "report", yaml_text=CUSTOM_REPORT, name="my-doc-flow")
    builtin_started, _ = sh.ok_start(rp, composition="core-stage1")
    kit_json = rp.common / "agent-flow" / "kit" / "kit.json"
    rec = json.loads(kit_json.read_text(encoding="utf-8"))
    rec["kit"]["capabilities"] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"]
    kit_json.write_text(json.dumps(rec), encoding="utf-8")

    spec = sh.write(tmp_path / "spec.md", REPORT_SPEC)
    refused = sh.start(rp, "--spec", str(spec), composition="my-doc-flow", binary=af_bin)
    assert refused.returncode == 78, refused.stdout + refused.stderr
    assert "kit_upgrade_blocked" in refused.stderr, refused.stderr
    assert json.loads(kit_json.read_text(encoding="utf-8"))["kit"]["capabilities"] == [
        "afdesk/1",
        "afdesk/2",
        "afdesk/3",
        "afdesk/4",
        "afdesk/5",
    ]
    assert sh.af(rp, "abort", "--run", builtin_started["run"]).returncode == 0

    rp_pr = _repo_with_custom(af_bin, tmp_path / "pr")
    sh.ok_start(rp_pr, composition="core-stage1")
    kit_json_pr = rp_pr.common / "agent-flow" / "kit" / "kit.json"
    rec_pr = json.loads(kit_json_pr.read_text(encoding="utf-8"))
    rec_pr["kit"]["capabilities"] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"]
    kit_json_pr.write_text(json.dumps(rec_pr), encoding="utf-8")
    started_pr, _ = sh.ok_start(rp_pr, composition="two-phase")
    assert started_pr["run"]
