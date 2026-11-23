"""`figure-out@1`: investigation runs that end in a report and a person's decision, never in a code
change (proposal `docs/design/proposals/figure-out-graph.md` §3–§7, guards 1–7 of §7).

    spec → explore → findings → decide(approval) → done(report)

A run is started for real with ``--composition figure-out@1`` on an installed leader. The "worker"
commits into the int ws with plain git (a report at ``.agent-flow/findings.md``, sometimes code it
must not commit) and writes the handoff a work node needs to leave. ``continue`` records the
controller's ``evidence.findings`` (scope, existence, size, UTF-8, secret shape — digests and counts
only), waits for the person at ``decide`` (``wait{user_decision_pending}`` with the token only in
``approval_command``) and ends with ``run.done{disposition: report}``: no push, no PR, no leader
fast-forward.

Read here: the ledger, ``continue``'s report and v1 lines, the worker render the rework emits, the
pinned git's call log and the leader's refs. Nothing here imports the implementation, and no model is
called. The fixture-ledger cases (no implementation involved in writing them) hold the `done(report)`
premise apart from the graph that normally guards it.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path

import decl_helpers as dh
import graph_helpers as gh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

REPO = Path(__file__).resolve().parent.parent
ASSET = REPO / "assets" / "compositions" / "figure-out" / "1.yaml"
CORE = REPO / "assets" / "compositions" / "core-stage1" / "1.yaml"

# The graph of the proposal §3, as written there (the shipped asset carries the same nodes and routes).
DESIGN_GRAPH = """\
id: figure-out
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec, phase: spec_pending}
  explore:  {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/explore.md,
             collector: true, rounds_max: policy.review_rounds_max}
  findings: {kind: findings, phase: verifying}
  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}
  done:     {kind: done, disposition: report}
routes:
  spec:     {baselined: explore}
  explore:  {exited: findings}
  findings: {bound: decide, unbound: explore}
  decide:   {approve: done, reject: explore, skipped: '@blocked'}
"""

PY = {"pyproject.toml": "[project]\nname = \"x\"\n", "src/lib.py": "ANSWER = 42\n"}
HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
FINDINGS = ".agent-flow/findings.md"
SPEC = "# SPEC\n\n- S1: explain how src/lib.py computes ANSWER (verify: manual)\n"
REPORT = "# Findings\n\nsrc/lib.py sets ANSWER to the constant 42; nothing computes it.\n"
REPORT_B = "# Findings\n\nANSWER is the literal 42 in src/lib.py (line 1); no caller changes it.\n"
SECRET = "ghp_" + "a1B2c3D4e5" * 4
TEAM_ON_DONE = "schema: 1\npolicy_envelope:\n  leader_ff: on_done\n"


# --- helpers ---------------------------------------------------------------------------------------

def _sha256(text: str | bytes) -> str:
    data = text.encode("utf-8") if isinstance(text, str) else text
    return hashlib.sha256(data).hexdigest()


def _setup(af_bin: Path, tmp_path: Path, *, team: str | None = None, start_args: tuple[str, ...] = (),
           start_env: dict | None = None, toolbin: bool = False, remote: bool = False):
    """An installed leader, a started figure-out run whose spec is committed, at its first explore render."""
    install_args: tuple[str, ...] = ()
    log = None
    if toolbin:
        wrapper, log = sh.git_wrapper(tmp_path)
        install_args = ("--toolchain", f"git={wrapper}")
    files = dict(PY)
    if team is not None:
        files[".agent-flow/team.yaml"] = team
    rp = sh.setup(af_bin, tmp_path, files=files, install_args=install_args)
    origin = None
    if remote:
        # A remote the run must never push to (configured before the run pins the repository metadata).
        origin = tmp_path / "origin.git"
        subprocess.run(["git", "init", "-q", "--bare", str(origin)], check=True, capture_output=True)
        rp.git("remote", "add", "origin", str(origin))
        rp.git("push", "-q", "origin", "main")
    spec = sh.write(tmp_path / "spec.md", SPEC)
    body, _ = sh.ok_start(rp, "--spec", str(spec), *start_args, composition="figure-out@1", extra_env=start_env)
    sh.commit_spec(rp, sh.ws_of(body))
    first = sh.cont(rp, body["run"], extra_env=HOST if start_env is None else start_env)
    assert first.returncode == 0, first.stdout + first.stderr
    assert sh.report(first)["decision"] == {"decision": "render"}, first.stdout
    return rp, body, log, origin


def _attest(rp, body) -> None:
    """The handoff bound to the int ws HEAD with `open_decisions` stated (design §35 4; no plan in this graph)."""
    run, ws = body["run"], sh.ws_of(body)
    invocation = ""
    for r in sh.records(rp, run):
        if r["type"] == "node.entered":
            invocation = r["payload"]["invocation"]
        elif r["type"] == "edge.taken":
            invocation = r["payload"]["to_invocation"]
    attempt = sh.of_type(rp, run, "attempt.reserved")[-1]["payload"]["attempt"]
    binding = {"invocation": invocation, "attempt": attempt, "spec_rev": 1, "plan_rev": None,
               "sha": rp.git("rev-parse", "HEAD", cwd=ws)}
    doc = {"schema": 1, "binding": binding, "objective": "the investigation", "non_goals": [], "decisions": [],
           "remaining_criteria": [], "blockers": [], "evidence_refs": [], "uncommitted_diff_digest": None,
           "open_decisions": []}
    scratch = ws / ".agent-flow-scratch"
    scratch.mkdir(exist_ok=True)
    (scratch / "handoff.json").write_text(json.dumps(doc), encoding="utf-8")


def _commit(rp, body, files: dict[str, str | None], message: str = "explore") -> str:
    """The worker's commit in the int ws (``None`` removes a file); returns the new HEAD."""
    ws = sh.ws_of(body)
    for rel, text in files.items():
        if text is None:
            rp.git("rm", "-q", "-f", "--", rel, cwd=ws)
            continue
        path = ws / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        rp.git("add", "-f", "--", rel, cwd=ws)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "--allow-empty", "-m", message, cwd=ws)
    _attest(rp, body)
    return rp.git("rev-parse", "HEAD", cwd=ws)


def _findings(rp, body) -> list[dict]:
    return [r["payload"] for r in sh.of_type(rp, body["run"], "evidence.findings")]


def _approvals(rp, body) -> list[dict]:
    return [r["payload"] for r in sh.of_type(rp, body["run"], "approval.findings")]


def _paths_entered(rp, body) -> list[str]:
    return [r["payload"]["to_path"] for r in sh.of_type(rp, body["run"], "edge.taken")]


def _edges_from(rp, body, path: str) -> list[dict]:
    """The edges taken out of every invocation of the node ``path``."""
    invocations = set()
    for r in sh.records(rp, body["run"]):
        if r["type"] == "edge.taken" and r["payload"]["to_path"] == path:
            invocations.add(r["payload"]["to_invocation"])
    return [r["payload"] for r in sh.of_type(rp, body["run"], "edge.taken")
            if r["payload"]["from_invocation"] in invocations]


def _token(command: str, verb: str = "approve") -> str:
    match = re.fullmatch(r"af continue --worktree int-\S+ --approve ([0-9a-f]{64})", command)
    assert match, command
    return match.group(1)


def _decide(rp, body, verb: str, token: str, *extra: str, path: str = "/usr/bin:/bin"):
    return ih.run(rp.binary, "continue", "--worktree", f"int-{body['run']}", f"--{verb}", token, *extra,
                  cwd=rp.leader, home=rp.home, extra_env=HOST, path=path)


def _ledger_bytes(rp, body) -> bytes:
    return sh.ledger_path(rp, body["run"]).read_bytes()


def _worker_render(rp, body) -> str:
    emitted = [r["payload"] for r in sh.of_type(rp, body["run"], "render.emitted")
               if r["payload"]["role"] == "worker"]
    return (rp.common / "agent-flow" / emitted[-1]["render_ref"]["path"]).read_text(encoding="utf-8")


WAITING = {"decision": "wait", "on": "user_decision_pending"}


def _to_decide(rp, body, report: str = REPORT) -> tuple[str, subprocess.CompletedProcess[str]]:
    """Commit a report-only change and `continue`: the report is bound and the run waits at decide."""
    head = _commit(rp, body, {FINDINGS: report})
    waiting = sh.cont(rp, body["run"], extra_env=HOST)
    assert waiting.returncode == 0, waiting.stdout + waiting.stderr
    assert sh.report(waiting)["decision"] == WAITING, waiting.stdout + waiting.stderr
    return head, waiting


# --- guard 1: the graph and the validator -------------------------------------------------------

def _check_text(af_bin: Path, tmp_path: Path, name: str, text: str):
    return dh.check(af_bin, "composition", dh.write(tmp_path / name / "graph.yaml", text))


def _codes(result) -> list[str]:
    assert result.returncode == 2, result.stdout + result.stderr
    errors = json.loads(result.stdout)["errors"]
    assert all(set(e) >= {"code", "path", "message", "related"} for e in errors)
    return [e["code"] for e in errors]


def test_figure_out_graph_validates_and_a_variant_that_skips_findings_is_v10r(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 1·§3·§5 — 설계 §3의 `figure-out@1` 그래프(그리고 배포 자산)는 validator 발견 0건이다.
    `findings`를 우회하는 변형(`explore → decide`)은 V10r(a)로 거부된다(내장과 달라 `load`에서도 거부 — compose 단위 시험).
    같은 그래프라도 내장과 바이트가 다르면 1단계 kind(`approval`·`findings`) 예외가 없다(V12)."""
    ok = _check_text(af_bin, tmp_path, "design", DESIGN_GRAPH)
    assert ok.returncode == 0, ok.stdout + ok.stderr
    body = json.loads(ok.stdout)
    assert body["ok"] is True and body["errors"] == [], body["errors"]
    kinds = {n["name"]: n["kind"] for n in body["expanded"]["nodes"]}
    assert kinds == {"spec": "spec", "explore": "agent_step", "findings": "findings", "decide": "approval",
                     "done": "done"}
    # Rework edges into the explore collector break both cycles; no plan node, no plan revision edges.
    edges = {(e["from"], e["key"]): (e["to"], e["class"]) for e in body["expanded"]["edges"]}
    assert edges[("findings", "unbound")] == ("explore", "rework")
    assert edges[("decide", "reject")] == ("explore", "rework")
    assert edges[("decide", "approve")] == ("done", "forward")
    assert not [e for e in body["expanded"]["edges"] if e["key"] == "stale(plan)"]
    # The shipped asset is the same graph (V19: the kit runs its built-in data).
    shipped = dh.check(af_bin, "composition", ASSET)
    assert shipped.returncode == 0, shipped.stdout + shipped.stderr
    assert json.loads(shipped.stdout)["digest_expanded"] == body["digest_expanded"]

    skipped = DESIGN_GRAPH.replace("  explore:  {exited: findings}\n", "  explore:  {exited: decide}\n")
    assert skipped != DESIGN_GRAPH
    assert "V10r" in _codes(_check_text(af_bin, tmp_path, "skip", skipped))
    # The kit-graph exemption for the stage-5 `approval` and the new `findings` kind is the built-in only.
    renamed = DESIGN_GRAPH.replace("phase: deciding", "phase: waiting")
    codes = _codes(_check_text(af_bin, tmp_path, "renamed", renamed))
    assert codes.count("V12") == 2, codes


def test_report_disposition_never_relaxes_the_pr_graph(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 1·M2·§3.3 — V09·V10은 `disposition: pr`인 `done`에 그대로 걸린다:
    verify를 뺀 `core-stage1@1`은 V09로 거부되고, `disposition: report`로 바꾼 `core-stage1@1`은 V10r로 거부되며,
    닫힌 enum 밖 disposition은 V01이다."""
    base = CORE.read_text(encoding="utf-8")
    assert _check_text(af_bin, tmp_path, "ok", base).returncode == 0
    no_verify = (base.replace("  verify:     {kind: verify, phase: verifying, scope: run}\n", "")
                 .replace("  work:       {exited: verify}\n", "  work:       {exited: review}\n")
                 .replace("  verify:     {green: review, fail: work, error: '@blocked'}\n", ""))
    assert "kind: verify" not in no_verify and "exited: review" in no_verify
    assert "V09" in _codes(_check_text(af_bin, tmp_path, "no-verify", no_verify))
    report = base.replace("disposition: pr", "disposition: report")
    assert report != base
    assert "V10r" in _codes(_check_text(af_bin, tmp_path, "report", report))
    report_no_verify = no_verify.replace("disposition: pr", "disposition: report")
    codes = _codes(_check_text(af_bin, tmp_path, "report-no-verify", report_no_verify))
    assert "V10r" in codes, codes
    other = base.replace("disposition: pr", "disposition: merge")
    assert "V01" in _codes(_check_text(af_bin, tmp_path, "other", other))


# --- guard 2: the normal path ------------------------------------------------------------------------

def _gh_shim(tmp_path: Path) -> tuple[Path, Path]:
    """A `gh` that logs every call and fails, next to the logging git: any PR attempt leaves a line."""
    directory = tmp_path / "toolbin"
    log = directory / "gh.log"
    shim = directory / "gh"
    shim.write_text(f"#!/bin/sh\nprintf '%s\\n' \"$*\" >> {log}\nexit 1\n", encoding="utf-8")
    shim.chmod(0o755)
    return directory, log


def test_report_only_commit_is_bound_waits_for_the_person_and_ends_as_a_report(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 2·§3.1·§3.3·§3.4 — spec commit → 보고서만 커밋 → `evidence.findings{unbound: []}`(digest·크기만) →
    `decide`에서 사람을 기다린다(`next_command`는 읽기 전용 status, token은 `approval_command`에만, 승인 전 `done` 0) →
    `--approve <token>` → `run.done{disposition: report}`. `leader_ff: on_done`이 pin돼 있어도 leader 바이트·ref·reflog는 그대로이고
    push·PR·leader ff 시도는 0이다(pinned git 호출 기록·`gh` 기록·원격 ref로 직접 관측)."""
    rp, body, git_log, origin = _setup(af_bin, tmp_path, team=TEAM_ON_DONE, toolbin=True, remote=True)
    run, ws = body["run"], sh.ws_of(body)
    assert sh.one(rp, run, "policy.pinned")["leader_ff"] == "on_done"
    assert sh.one(rp, run, "bundle.pinned")["graph"]["id"] == "figure-out"
    head, waiting = _to_decide(rp, body)

    [found] = _findings(rp, body)
    assert found["sha"] == head and found["unbound"] == [] and found["outside_paths"] == 0, found
    assert found["blob_oid"] == rp.git("rev-parse", f"{head}:{FINDINGS}", cwd=ws)
    assert found["bytes"] == len(REPORT.encode("utf-8")) and found["sha256"] == _sha256(REPORT)
    assert [e["key"] for e in _edges_from(rp, body, "findings")] == ["bound"]
    assert _paths_entered(rp, body)[-1] == "decide"
    # The person is asked: the token only in approval_command, never in next_command.
    status = sh.status_json(waiting)
    assert status["status"] == "running" and status["reason"] == "user_decision_pending", status
    lines = sh.lines(waiting)
    assert lines["next_command"] == f"af status --worktree int-{run}"
    token = _token(lines["approval_command"])
    assert token not in lines["next_command"] and status["approval_command"] == lines["approval_command"]
    assert sh.lines(sh.af(rp, "status", "--run", run, extra_env=HOST))["approval_command"] == lines["approval_command"]
    # No done before the approval: the same wait again, nothing recorded for it.
    again = sh.cont(rp, run, extra_env=HOST)
    assert again.returncode == 0 and sh.report(again)["decision"] == WAITING
    assert not sh.of_type(rp, run, "run.done") and _approvals(rp, body) == []
    assert "done" not in _paths_entered(rp, body)
    # The ledger holds digests and counts only: no line of the report.
    ledger = _ledger_bytes(rp, body)
    for line in REPORT.splitlines():
        if line.strip():
            assert line.encode("utf-8") not in ledger, line

    ref = rp.git("rev-parse", "refs/heads/main")
    reflog = rp.git("reflog", "--format=%H %gs", "refs/heads/main")
    leader_status = rp.git("status", "--porcelain=v1", "--untracked-files=all")
    remote_refs = subprocess.run(["git", "ls-remote", str(origin)], check=True, capture_output=True,
                                 text=True).stdout
    toolbin, gh_log = _gh_shim(tmp_path)
    calls = len(sh.git_log(git_log))
    done = _decide(rp, body, "approve", token, path=f"{toolbin}:/usr/bin:/bin")
    assert done.returncode == 0, done.stdout + done.stderr
    assert sh.report(done)["decision"] == {"decision": "done"}, done.stdout + done.stderr
    assert sh.one(rp, run, "run.done") == {"sha": head, "disposition": "report"}
    [approved] = _approvals(rp, body)
    assert approved["decision"] == "approve" and approved["display_sha256"] == found["sha256"], approved
    assert approved["authorized_by"]["kind"] == "human"
    decide_inv = [r["payload"]["to_invocation"] for r in sh.of_type(rp, run, "edge.taken")
                  if r["payload"]["to_path"] == "decide"][-1]
    assert approved["node_invocation"] == decide_inv
    # Zero push, PR and leader fast-forward attempts, observed directly.
    made = sh.git_log(git_log)[calls:]
    assert made, "the approving continue ran no pinned git at all"
    assert [c["argv"] for c in made if c["sub"] in ("push", "send-pack", "update-ref", "read-tree")] == []
    assert not gh_log.exists(), gh_log.read_text()
    assert "leader_ff" not in sh.report(done)["observed"]
    assert not sh.of_type(rp, run, "leader_ff.skipped")
    assert rp.git("rev-parse", "refs/heads/main") == ref
    assert rp.git("reflog", "--format=%H %gs", "refs/heads/main") == reflog
    assert rp.git("status", "--porcelain=v1", "--untracked-files=all") == leader_status
    assert not (rp.leader / FINDINGS).exists()
    assert subprocess.run(["git", "ls-remote", str(origin)], check=True, capture_output=True,
                          text=True).stdout == remote_refs
    # The run is done as a report, not as a code change.
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", "--run", run))["runs"]}[run]
    assert row["decision"] == {"decision": "done"} and row["disposition"] == "report", row


def _figure_out_digest(af_bin: Path) -> str:
    shipped = dh.check(af_bin, "composition", ASSET)
    assert shipped.returncode == 0, shipped.stdout + shipped.stderr
    return json.loads(shipped.stdout)["digest_expanded"]


def _fixture_at_done(af_bin: Path, *, approval: dict | None) -> list[dict]:
    """A figure-out ledger whose `done` was entered from `decide` — with or without a recorded approval."""
    bundle = lf.bundle_pinned()
    bundle["payload"]["graph"].update(id="figure-out", digest_expanded=_figure_out_digest(af_bin), prompts={})
    tree = lf.evidence_tree(lf.SHA_B, [".agent-flow/spec.md", FINDINGS])
    findings = lf.rec("evidence.findings", {"node_invocation": "i3", "sha": lf.SHA_B, "blob_oid": "e" * 40,
                                            "bytes": 12, "sha256": lf.DIGEST, "outside_paths": 0,
                                            "unbound": []})
    records = [lf.run_created(), lf.policy_pinned(), bundle, lf.node_entered("i1", "spec", "spec"),
               lf.spec_baselined(), lf.edge_taken("i1", "baselined", "explore", "i2"),
               lf.attempt_reserved("t1", 1), tree, lf.edge_taken("i2", "exited", "findings", "i3"),
               findings, lf.edge_taken("i3", "bound", "decide", "i4")]
    if approval is not None:
        records.append(lf.rec("approval.findings", {"decision": "approve", "node_invocation": "i4",
                                                    "authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED,
                                                    **approval}))
    records.append(lf.edge_taken("i4", "approve", "done", "i5"))
    return records


def test_done_report_premise_needs_the_approval_of_the_bound_report(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 2·M4·§3.3 — `done(report)`의 고정 전제는 tree·그 sha의 `evidence.findings{bound}`·
    그 보고서 digest의 `approval.findings{approve}`다: `decide`를 건너 `done`에 들어온 ledger는 승인이 없으면(또는 다른 digest의
    승인이면) `done_unmet{approval}`이고 `run.done`을 쓰지 않는다(대조군: 그 보고서의 승인이 있으면 `done`)."""
    repo = gh.repo(af_bin, tmp_path)
    missing = gh.Run(af_bin, repo, 1, _fixture_at_done(af_bin, approval=None))
    assert missing.decision() == {"decision": "blocked", "reason": "done_unmet", "missing": ["approval"]}
    assert "run.done" not in missing.types()
    other = gh.Run(af_bin, repo, 2, _fixture_at_done(af_bin, approval={"display_sha256": "f" * 64}))
    assert other.decision() == {"decision": "blocked", "reason": "done_unmet", "missing": ["approval"]}
    assert "run.done" not in other.types()
    control = gh.Run(af_bin, repo, 3, _fixture_at_done(af_bin, approval={"display_sha256": lf.DIGEST}))
    assert control.decision() == {"decision": "done"}
    assert control.records()[-1]["type"] == "run.done"
    assert control.records()[-1]["payload"] == {"sha": lf.SHA_B, "disposition": "report"}


# --- guard 3: a code change is never a report ------------------------------------------------------

def test_a_committed_code_change_is_code_changed_and_a_revert_is_bound(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 3·M1·§3.1 2 — base..HEAD에 spec·보고서 밖 경로가 있으면 `code_changed`(밖 경로는 수만)
    → `explore`(rework, round 1), `decide`·`done`에 닿지 않고 approval 명령도 없다. 되돌린 commit은 범위 비교라 `bound`."""
    rp, body, _, _ = _setup(af_bin, tmp_path)
    run = body["run"]
    _commit(rp, body, {FINDINGS: REPORT, "src/lib.py": "ANSWER = 43\n", "scratch.py": "print(1)\n"})
    result = sh.cont(rp, run, extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    [found] = _findings(rp, body)
    assert found["unbound"] == ["code_changed"] and found["outside_paths"] == 2, found
    [edge] = _edges_from(rp, body, "findings")
    assert (edge["key"], edge["to_path"], edge["class"], edge.get("collector"), edge.get("round")) == (
        "unbound", "explore", "rework", "explore", 1)
    assert "decide" not in _paths_entered(rp, body) and "done" not in _paths_entered(rp, body)
    assert "approval_command" not in sh.lines(result)
    assert sh.report(result)["decision"] == {"decision": "render"}
    assert "rework: the report is not bound (code_changed) — " in result.stderr, result.stderr
    text = _worker_render(rp, body)
    seq = sh.of_type(rp, run, "evidence.findings")[0]["seq"]
    assert "## Rework reasons" in text and f"- findings seq {seq}: unbound — code_changed" in text, text
    assert not sh.of_type(rp, run, "run.done")
    # Reverting the code in a new commit makes base..HEAD report-only again.
    head = _commit(rp, body, {"src/lib.py": "ANSWER = 42\n", "scratch.py": None}, "revert")
    bound = sh.cont(rp, run, extra_env=HOST)
    assert sh.report(bound)["decision"] == WAITING, bound.stdout + bound.stderr
    last = _findings(rp, body)[-1]
    assert last["sha"] == head and last["unbound"] == [] and last["outside_paths"] == 0, last


def test_a_truncated_changed_path_list_is_code_changed(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 M5·§3.1 2 — `changed_paths_truncated: true`면 판정하지 않고 `code_changed`(fail-closed):
    `changed_paths_max: 1`에서 spec과 보고서만 바꾼 commit도 목록이 잘리므로 `bound`가 아니다."""
    team = "schema: 1\npolicy_envelope:\n  changed_paths_max: 1\n"
    rp, body, _, _ = _setup(af_bin, tmp_path, team=team)
    run = body["run"]
    assert sh.one(rp, run, "policy.pinned")["changed_paths_max"] == 1
    _commit(rp, body, {FINDINGS: REPORT})
    result = sh.cont(rp, run, extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    tree = sh.of_type(rp, run, "evidence.tree")[-1]["payload"]
    assert tree["changed_paths_truncated"] is True, tree
    [found] = _findings(rp, body)
    assert found["unbound"] == ["code_changed"], found
    assert [e["key"] for e in _edges_from(rp, body, "findings")] == ["unbound"]
    assert "decide" not in _paths_entered(rp, body)


# --- guard 4: format checks ------------------------------------------------------------------------

def test_no_report_is_missing_and_a_secret_shaped_report_never_reaches_the_ledger(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 4·§3.1 3–4 — 보고서 없는 commit은 `missing`; 비밀 모양 보고서는 `secret_shaped`이고
    ledger 전체와 run 디렉터리 어디에도 그 원문이 없다. 둘 다 `explore`로 돌아가고 `decide`에 닿지 않는다."""
    rp, body, _, _ = _setup(af_bin, tmp_path / "missing")
    _commit(rp, body, {}, "nothing written")
    result = sh.cont(rp, body["run"], extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    [found] = _findings(rp, body)
    assert found["unbound"] == ["missing"] and found["blob_oid"] is None and found["bytes"] == 0, found
    assert [e["key"] for e in _edges_from(rp, body, "findings")] == ["unbound"]

    rp, body, _, _ = _setup(af_bin, tmp_path / "secret")
    _commit(rp, body, {FINDINGS: f"# Findings\n\nthe log shows token {SECRET} in the request\n"})
    result = sh.cont(rp, body["run"], extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    [found] = _findings(rp, body)
    assert found["unbound"] == ["secret_shaped"], found
    assert [e["key"] for e in _edges_from(rp, body, "findings")] == ["unbound"]
    assert "decide" not in _paths_entered(rp, body)
    assert SECRET.encode() not in _ledger_bytes(rp, body)
    for path in lf.run_dir(rp.common, body["run"]).rglob("*"):
        if path.is_file():
            assert SECRET.encode() not in path.read_bytes(), path


# --- guard 5: the token approves the displayed bytes only ----------------------------------------

def test_a_token_of_an_earlier_report_never_approves_the_current_one(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 5·M3·§3.4 — token은 표시된 보고서 digest에 결속된다: 첫 보고서를 reject해 explore가
    두 번째 라운드를 돈 뒤, 첫 라운드의 token으로 approve하면 거부된다(rc 2, 승인 기록·전진 0, 같은 대기). 지금 보고서의 token만
    승인한다."""
    rp, body, _, _ = _setup(af_bin, tmp_path)
    run = body["run"]
    _, first = _to_decide(rp, body, REPORT)
    old = _token(sh.lines(first)["approval_command"])
    rejected = _decide(rp, body, "reject", old)
    assert rejected.returncode == 0, rejected.stdout + rejected.stderr
    assert sh.report(rejected)["decision"] == {"decision": "render"}
    assert "rework: the user rejected the report — " in rejected.stderr, rejected.stderr
    assert [a["decision"] for a in _approvals(rp, body)] == ["reject"]
    _, second = _to_decide(rp, body, REPORT_B)
    current = _token(sh.lines(second)["approval_command"])
    assert current != old
    before = _ledger_bytes(rp, body)
    refused = _decide(rp, body, "approve", old)
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert "approval token" in refused.stderr
    assert [a["decision"] for a in _approvals(rp, body)] == ["reject"]
    assert not sh.of_type(rp, run, "run.done")
    assert "done" not in _paths_entered(rp, body)
    after = _ledger_bytes(rp, body)
    assert b'"approval.findings"' not in after[len(before):]
    assert sh.report(sh.cont(rp, run, extra_env=HOST))["decision"] == WAITING
    done = _decide(rp, body, "approve", current)
    assert sh.report(done)["decision"] == {"decision": "done"}, done.stdout + done.stderr
    assert _approvals(rp, body)[-1]["display_sha256"] == _sha256(REPORT_B)


def test_ledger_approval_survives_missing_delegate_keeper(af_bin: Path, tmp_path: Path):
    rp, body, _, _ = _setup(af_bin, tmp_path)
    run = body["run"]
    _, first = _to_decide(rp, body, REPORT)
    pin = lf.run_dir(rp.common, run) / "scope.json"
    assert not pin.exists()
    delegated = json.dumps({
        "schema": 1,
        "root": str(tmp_path / "missing" / "afdesk-root.service" / "afdesk"),
        "grade": "A",
        "delegated": True,
        "state_root": str(rp.home / ".local/state/agent-flow"),
    })
    pin.write_text(delegated)

    refused = _decide(rp, body, "reject", "invalid-token")
    assert refused.returncode == 2, refused.stdout + refused.stderr
    assert not _approvals(rp, body)
    rejected = _decide(rp, body, "reject", _token(sh.lines(first)["approval_command"]))
    assert rejected.returncode == 0, rejected.stdout + rejected.stderr
    assert sh.report(rejected)["decision"] == {"decision": "render"}

    pin.unlink()
    _, second = _to_decide(rp, body, REPORT_B)
    pin.write_text(delegated)
    approved = _decide(rp, body, "approve", _token(sh.lines(second)["approval_command"]))
    assert sh.report(approved)["decision"] == {"decision": "done"}, approved.stdout + approved.stderr
    assert [a["decision"] for a in _approvals(rp, body)] == ["reject", "approve"]
    assert not (tmp_path / "missing").exists()


# --- guard 6: nobody to ask ---------------------------------------------------------------------------

def test_a_ci_run_is_approval_unavailable_and_a_harness_run_waits_for_the_user(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 6·§3.4·§3.5 — `ci: block`: CI principal의 run은 `decide`에서 `approval_unavailable`(rc 2,
    approval 명령 없음, `--approve`는 거부). 하네스 principal은 답하지 않는다(`authorized_by_allowed: [human]`):
    `wait{user_decision_pending}`이고 하네스 결과로는 `waiting_user_decision`이다."""
    ci = {"CI": "1"}
    rp, body, _, _ = _setup(af_bin, tmp_path / "ci", start_args=("--no-approval",), start_env=ci)
    run = body["run"]
    _commit(rp, body, {FINDINGS: REPORT})
    blocked = sh.cont(rp, run, extra_env=ci)
    assert blocked.returncode == 2, blocked.stdout + blocked.stderr
    assert sh.report(blocked)["decision"] == {"decision": "blocked", "reason": "approval_unavailable"}
    assert "approval_command" not in sh.lines(blocked)
    assert _findings(rp, body)[-1]["unbound"] == []
    refused = _decide(rp, body, "approve", "0" * 64)
    assert refused.returncode == 2 and _approvals(rp, body) == []
    assert not sh.of_type(rp, run, "run.done")

    rp, body, _, _ = _setup(af_bin, tmp_path / "harness", start_args=("--harness",), start_env={})
    run = body["run"]
    _commit(rp, body, {FINDINGS: REPORT})
    waiting = sh.cont(rp, run)
    assert waiting.returncode == 0, waiting.stdout + waiting.stderr
    final = sh.report(waiting)
    assert final["decision"] == WAITING
    assert "approval_command" not in sh.lines(waiting)
    import sys
    sys.path.insert(0, str(REPO))
    from evals.skills.harness import runner  # the scenario harness's result classification (§35 17)
    assert runner.outcome(final) == "waiting_user_decision"
    refused = ih.run(rp.binary, "continue", "--run", run, "--approve", "0" * 64, cwd=rp.leader, home=rp.home)
    assert refused.returncode == 2 and _approvals(rp, body) == []


# --- guard 7: a person who keeps rejecting ends the run's rounds ----------------------------------

def test_rejecting_more_than_review_rounds_max_times_is_rework_cap(af_bin: Path, tmp_path: Path):
    """제안 figure-out-graph §7 guard 7·§3 순환·§3.4 — reject는 `explore` collector의 rework round를 쓴다: `review_rounds_max`(3)번
    다음 reject는 `rework_cap`(abort-only)이고 다시 `continue`해도 그대로다. reject 사유(`--text`)는 비밀 검사 뒤 digest만 ledger에
    남고 다음 explore render의 Rework reasons에 데이터 블록으로 들어가며, 비밀 모양 사유는 기록 없이 거부된다."""
    rp, body, _, _ = _setup(af_bin, tmp_path)
    run = body["run"]
    rounds = sh.one(rp, run, "policy.pinned")["review_rounds_max"]
    assert rounds == 3
    reason = "the report does not say where ANSWER is read"
    for n in range(rounds):
        _, waiting = _to_decide(rp, body, REPORT + f"\nround {n}\n")
        token = _token(sh.lines(waiting)["approval_command"])
        if n == 0:
            secret = _decide(rp, body, "reject", token, "--text", f"see {SECRET}")
            assert secret.returncode == 2 and _approvals(rp, body) == []
            assert SECRET.encode() not in _ledger_bytes(rp, body)
            back = _decide(rp, body, "reject", token, "--text", reason)
        else:
            back = _decide(rp, body, "reject", token)
        assert back.returncode == 0 and sh.report(back)["decision"] == {"decision": "render"}, back.stdout
        edge = _edges_from(rp, body, "decide")[-1]
        assert (edge["key"], edge["class"], edge.get("collector"), edge.get("round")) == (
            "reject", "rework", "explore", n + 1)
        if n == 0:
            text = _worker_render(rp, body)
            seq = sh.of_type(rp, run, "approval.findings")[-1]["seq"]
            assert f"- decide seq {seq}: reject" in text and reason in text, text
            assert reason.encode() not in _ledger_bytes(rp, body)
            assert _approvals(rp, body)[0]["text_sha256"] == _sha256(reason)
    _, waiting = _to_decide(rp, body, REPORT + "\nlast round\n")
    capped = _decide(rp, body, "reject", _token(sh.lines(waiting)["approval_command"]))
    assert capped.returncode == 2, capped.stdout + capped.stderr
    assert sh.report(capped)["decision"] == {"decision": "blocked", "reason": "rework_cap"}
    assert sh.report(sh.cont(rp, run, extra_env=HOST))["decision"] == {"decision": "blocked", "reason": "rework_cap"}
    assert [a["decision"] for a in _approvals(rp, body)] == ["reject"] * (rounds + 1)
    assert not sh.of_type(rp, run, "run.done")
