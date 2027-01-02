"""Real CLI single-action receipts (#74, design §5/§6/§21).

Synthetic host marker follows the approval guards; no provider/AuthN claim.
"""
import json
import subprocess
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh
from afdesk.harness import seam_af_bin

HOST = {"CLAUDECODE": "1"}
# Secret-shaped for `secret_shaped()` (a GitHub token: `ghp_` + 30 or more alphanumerics).
SECRET = "ghp_" + "a1B2c3D4e5" * 4


def setup(af_bin, tmp_path, kind):
    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": '[project]\nname = "x"\n'})
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, "- S1: the work (verify: manual)\n")))
    token = None
    if kind == "approve":
        (rp.leader / "README.md").write_text("a user edit\n")
        blocked = sh.af(rp, "continue", "--run", body["run"], extra_env=HOST)
        token = sh.lines(blocked)["approval_command"].split()[-1]
    # Settle passive observations; inspect itself must not write.
    else:
        sh.af(rp, "continue", "--run", body["run"], extra_env=HOST)
    return rp, body, token


def request(rp, body, kind, token=None, number=1):
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    viewed = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--inspect-action", kind, extra_env=HOST)
    assert viewed.returncode == 0, viewed.stdout + viewed.stderr
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before
    ref = sh.report(viewed)["action"]
    doc = {"schema": 1, "command_id": lf.run_id(100 + number), "expected": ref,
           "action": {"kind": kind, **({"token": token} if kind == "approve" else {})}}
    path = rp.tmp / f"command-{number}.json"
    path.write_text(json.dumps(doc))
    return path, doc


def apply(rp, body, path, **kw):
    return sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--command", str(path), extra_env={**HOST, **kw})


@pytest.mark.parametrize("kind", ["approve", "takeover"])
def test_ack_loss_returns_original_receipt_without_next_action(af_bin, tmp_path, kind):
    rp, body, token = setup(af_bin, tmp_path, kind)
    path, doc = request(rp, body, kind, token)
    first = apply(rp, body, path)
    assert first.returncode == 0, first.stdout + first.stderr
    receipt = sh.report(first)["receipt"]
    assert sh.report(first)["state"] == "applied"
    # Approval-only must not leave spec; takeover-only must not leave plan.
    edges = sh.of_type(rp, body["run"], "edge.taken")
    assert len(edges) == (0 if kind == "approve" else 1)
    assert receipt["expected"] == doc["expected"]
    assert token is None or token not in sh.ledger_path(rp, body["run"]).read_text()
    # Other legitimate work advances after the original success was lost.
    if kind == "approve":
        assert sh.af(rp, "continue", "--run", body["run"], extra_env=HOST).returncode == 0
    assert sh.submit_plan(rp, body["run"], extra_env=HOST).returncode == 0
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    again = apply(rp, body, path)
    assert again.returncode == 0, again.stdout + again.stderr
    assert sh.report(again)["receipt"] == receipt
    assert again.stdout == first.stdout
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before
    query = sh.af(rp, "continue", "--run", body["run"], "--resolve-command", doc["command_id"])
    assert sh.report(query)["receipt"] == receipt
    assert sh.af(rp, "replay", "--run", body["run"]).returncode == 0
    # New ordinary work still progresses.
    assert sh.af(rp, "continue", "--run", body["run"], extra_env=HOST).returncode == 0
    assert sh.of_type(rp, body["run"], "edge.taken")[-1]["payload"]["to_path"] == "work"


def test_conflicting_payload_and_stale_action_are_distinct(af_bin, tmp_path):
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, doc = request(rp, body, "takeover")
    second, _ = request(rp, body, "takeover", number=2)
    assert apply(rp, body, path).returncode == 0
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    stale = apply(rp, body, second)
    assert stale.returncode == 2 and sh.report(stale)["state"] == "superseded"
    doc["expected"]["head"] = "0" * 64
    path.write_text(json.dumps(doc))
    conflict = apply(rp, body, path)
    assert conflict.returncode == 2 and sh.report(conflict)["state"] == "conflict"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


@pytest.mark.parametrize("point,applied", [("before", False), ("after", True)])
@pytest.mark.parametrize("kind", ["approve", "takeover"])
def test_process_crash_before_or_after_atomic_action(af_bin, tmp_path, point, applied, kind):
    rp, body, token = setup(af_bin, tmp_path, kind)
    path, doc = request(rp, body, kind, token)
    killed = apply(rp, body, path, **{f"AF_TEST_KILL_{point.upper()}": "command.applied"})
    assert killed.returncode == -9, killed.stdout + killed.stderr
    rows = sh.records(rp, body["run"])
    assert sum(r["type"] == "command.applied" for r in rows) == int(applied)
    if kind == "takeover":
        assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 1 + int(applied)
        assert len(sh.of_type(rp, body["run"], "cost.call")) == 1 + int(applied)
    else:
        assert len(sh.of_type(rp, body["run"], "approval.leader_drift_ack")) == int(applied)
    retry = apply(rp, body, path)
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert len(sh.of_type(rp, body["run"], "command.applied")) == 1


def test_same_command_concurrent_delivery_applies_once(af_bin, tmp_path):
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, _ = request(rp, body, "takeover")
    procs = [subprocess.Popen([str(rp.binary), "continue", "--worktree", body["ws"]["name"], "--command", str(path)],
                             cwd=rp.leader, env=ih.env(rp.home, HOST), stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True) for _ in range(3)]
    receipts = []
    for proc in procs:
        out, err = proc.communicate(timeout=90)
        assert proc.returncode == 0, out + err
        receipts.append(json.loads(out.splitlines()[0])["receipt"])
    assert receipts[0] == receipts[1] == receipts[2]
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 2


def test_rename_error_is_unknown_then_resolves_original_effect(tmp_path):
    rp, body, _ = setup(seam_af_bin(), tmp_path, "takeover")
    path, doc = request(rp, body, "takeover")
    failed = apply(rp, body, path, AF_TEST_COMMAND_FAULT="after_rename")
    assert failed.returncode == 1 and sh.report(failed)["state"] == "unknown"
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 2
    retry = apply(rp, body, path)
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 2
    assert sh.report(retry)["receipt"]["command_id"] == doc["command_id"]


def test_different_commands_for_same_action_do_not_rotate_the_next_attempt(af_bin, tmp_path):
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    paths = [request(rp, body, "takeover", number=i)[0] for i in (1, 2)]
    procs = [subprocess.Popen([str(rp.binary), "continue", "--worktree", body["ws"]["name"], "--command", str(path)],
                             cwd=rp.leader, env=ih.env(rp.home, HOST), stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True) for path in paths]
    states = []
    for proc in procs:
        out, err = proc.communicate(timeout=90)
        assert proc.returncode in (0, 2), out + err
        states.append(json.loads(out.splitlines()[0])["state"])
    assert sorted(states) == ["applied", "superseded"]
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 2
    fresh, _ = request(rp, body, "takeover", number=3)
    assert apply(rp, body, fresh).returncode == 0
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 3


@pytest.mark.parametrize("kind", ["approve", "takeover"])
def test_receipt_and_effect_share_commit_even_at_effect_kill_seam(af_bin, tmp_path, kind):
    rp, body, token = setup(af_bin, tmp_path, kind)
    path, _ = request(rp, body, kind, token)
    effect = "approval.leader_drift_ack" if kind == "approve" else "attempt.reserved"
    killed = apply(rp, body, path, AF_TEST_KILL_AFTER=effect)
    assert killed.returncode == -9
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    assert len(sh.of_type(rp, body["run"], "command.applied")) == 1
    assert apply(rp, body, path).returncode == 0
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


def test_fresh_approval_checks_current_principal_and_report(af_bin, tmp_path):
    rp, body, token = setup(af_bin, tmp_path, "approve")
    path, _ = request(rp, body, "approve", token)
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    denied = sh.af(rp, "continue", "--worktree", body["ws"]["name"], "--command", str(path), extra_env={"CI": "true"})
    assert denied.returncode == 2 and sh.report(denied)["state"] == "rejected"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before
    (rp.leader / "README.md").write_text("a different user edit\n")
    stale = apply(rp, body, path)
    assert stale.returncode == 2 and sh.report(stale)["state"] == "superseded"
    assert not sh.of_type(rp, body["run"], "approval.leader_drift_ack")


@pytest.mark.parametrize("mutation", ["nonce", "principal", "effects", "action_ref", "payload_digest"])
def test_valid_hash_receipt_mutations_resolve_unknown(af_bin, tmp_path, mutation):
    import hashlib
    import graph_helpers as gh

    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, doc = request(rp, body, "takeover")
    assert apply(rp, body, path).returncode == 0
    rows = gh.strip(sh.records(rp, body["run"]))
    receipt = next(row["payload"] for row in rows if row["type"] == "command.applied")
    if mutation == "nonce":
        rows[receipt["effects"][0] - 1]["payload"]["nonce"] = "changed-nonce"
    elif mutation == "principal":
        receipt["principal"] = "harness"
    elif mutation == "effects":
        receipt["effects"] = [1, 2]
    elif mutation == "payload_digest":
        receipt["payload_digest"] = SECRET
    else:
        receipt["expected"]["invocation"] = "different"
        value = {k: v for k, v in receipt["expected"].items() if k != "input_digest"}
        receipt["expected"]["input_digest"] = hashlib.sha256(lf.canonical(value)).hexdigest()
    forged = lf.ledger_bytes(lf.seal(body["run"], rows))
    sh.ledger_path(rp, body["run"]).write_bytes(forged)
    assert sh.af(rp, "replay", "--run", body["run"]).returncode == 0
    query = sh.af(rp, "continue", "--run", body["run"], "--resolve-command", doc["command_id"])
    assert query.returncode == 1 and sh.report(query)["state"] == "unknown"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == forged


@pytest.mark.parametrize("change", ["actor", "extra_action_key", "schema", "invalid_id", "oversized"])
def test_closed_request_schema_rejects_before_writing(af_bin, tmp_path, change):
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, doc = request(rp, body, "takeover")
    if change == "actor":
        doc["actor"] = "human"
    elif change == "extra_action_key":
        doc["action"]["shell"] = "anything"
    elif change == "schema":
        doc["schema"] = 2
    elif change == "invalid_id":
        doc["command_id"] = "../other-run"
    path.write_text(json.dumps(doc) if change != "oversized" else " " * 32_769)
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    assert apply(rp, body, path).returncode == 2
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


def test_request_strings_enter_the_receipt_only_as_checked_controller_values(af_bin, tmp_path):
    """원장 해당 없음 — 설계 §5·§13(d)·§21(#74): `command.applied`와 그 `ActionRef`의 String 필드는 통제 값이다.
    요청이 대는 `command_id`·`expected.{run, head, input_digest}`는 모양(UUIDv7·소문자 hex 64)을 검사하고,
    `expected.invocation`은 모양 검사 없이 제어기가 지금 계산한 ActionRef와 같아야 하며(`input_digest`를 맞춰도
    Superseded), `principal`·`payload_digest`는 요청이 댈 수 없다(제어기가 유도·계산). 비밀 모양·잘못된 값은
    rc 2이고 원장은 바이트 그대로다 — writer의 공통 비밀 검사 밖인 이 필드들을 분류 guard가 통제 값으로 두는 근거."""
    import hashlib
    import re

    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, doc = request(rp, body, "takeover")
    ledger = sh.ledger_path(rp, body["run"])
    before = ledger.read_bytes()
    ref = doc["expected"]

    def digest(value):
        return hashlib.sha256(lf.canonical(value)).hexdigest()

    def refused(field, value, *, rebind=False):
        bad = json.loads(json.dumps(doc))
        *parents, name = field.split(".")
        node = bad
        for parent in parents:
            node = node[parent]
        node[name] = value
        if rebind:
            bad["expected"]["input_digest"] = digest({k: v for k, v in bad["expected"].items() if k != "input_digest"})
        path.write_text(json.dumps(bad))
        out = apply(rp, body, path)
        assert out.returncode == 2, (field, value, out.stdout + out.stderr)
        assert SECRET not in out.stdout + out.stderr, field
        assert ledger.read_bytes() == before, (field, value)
        return out

    v4 = doc["command_id"][:14] + "4" + doc["command_id"][15:]
    for field, value in (("command_id", SECRET), ("command_id", v4), ("command_id", doc["command_id"].upper()),
                         ("expected.run", SECRET), ("expected.run", ref["run"].upper()),
                         ("expected.head", SECRET), ("expected.head", ref["head"].upper()),
                         ("expected.input_digest", SECRET), ("expected.input_digest", ref["input_digest"].upper()),
                         ("expected.invocation", SECRET),
                         # derived by the controller, never taken from the request (closed schema)
                         ("principal", SECRET), ("payload_digest", "0" * 64), ("expected.principal", "human")):
        refused(field, value)
    # A matching input digest does not carry free text in: the whole ActionRef must equal the controller's.
    stale = refused("expected.invocation", SECRET, rebind=True)
    assert sh.report(stale)["state"] == "superseded"
    # The read-only lookup takes only a UUIDv7 id (argv check), so no free text names a receipt either.
    assert sh.af(rp, "continue", "--run", body["run"], "--resolve-command", SECRET).returncode == 2
    assert ledger.read_bytes() == before
    entered = [r["payload"]["invocation"] if r["type"] == "node.entered" else r["payload"]["to_invocation"]
               for r in sh.records(rp, body["run"]) if r["type"] in ("node.entered", "edge.taken")]

    path.write_text(json.dumps(doc))
    done = apply(rp, body, path)
    assert done.returncode == 0, done.stdout + done.stderr
    receipt = sh.one(rp, body["run"], "command.applied")
    assert receipt["command_id"] == doc["command_id"]
    assert receipt["expected"] == ref and ref["invocation"] == entered[-1]
    assert re.fullmatch(r"i[1-9][0-9]*", ref["invocation"])
    assert receipt["payload_digest"] == digest(doc)
    assert receipt["principal"] in {"human", "harness", "ci"}
    assert SECRET not in ledger.read_text("utf-8")


def test_schema_and_unstarted_resolution_are_read_only(af_bin, tmp_path):
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    schema = sh.af(rp, "continue", "--command-schema")
    assert schema.returncode == 0, schema.stdout + schema.stderr
    assert sh.report(schema)["schema"]["additionalProperties"] is False
    absent = sh.af(rp, "continue", "--run", body["run"], "--resolve-command", lf.run_id(999))
    assert absent.returncode == 0 and sh.report(absent)["state"] == "not_started"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before


def test_command_ids_are_scoped_to_the_selected_run(af_bin, tmp_path):
    a, ra, _ = setup(af_bin, tmp_path / "a", "takeover")
    b, rb, _ = setup(af_bin, tmp_path / "b", "takeover")
    pa, da = request(a, ra, "takeover")
    pb, db = request(b, rb, "takeover")
    assert da["command_id"] == db["command_id"]
    assert apply(a, ra, pa).returncode == 0
    before = sh.ledger_path(b, rb["run"]).read_bytes()
    wrong_run = apply(b, rb, pa)
    assert wrong_run.returncode == 2 and sh.report(wrong_run)["state"] == "rejected"
    assert sh.ledger_path(b, rb["run"]).read_bytes() == before
    assert apply(b, rb, pb).returncode == 0
    assert len(sh.of_type(a, ra["run"], "attempt.reserved")) == 2
    assert len(sh.of_type(b, rb["run"], "attempt.reserved")) == 2


def test_receipted_takeover_binds_and_redelivery_keeps_the_same_attempt(af_bin, tmp_path):
    import boundary_helpers as bh

    rp = sh.setup(af_bin, tmp_path, files={"pyproject.toml": '[project]\nname = "x"\n'})
    body, started = sh.ok_start(rp)
    assert sh.bind_output(rp, started, "af start --composition core-stage1", rp.leader, "session-a").returncode == 0
    # Settle passive state without advancing to a different graph node.
    sh.af(rp, "continue", "--run", body["run"], extra_env=HOST)
    path, _ = request(rp, body, "takeover")
    first = apply(rp, body, path)
    assert first.returncode == 0, first.stdout + first.stderr
    lost_response_retry = apply(rp, body, path)
    assert lost_response_retry.stdout == first.stdout
    command = f"af continue --worktree {body['ws']['name']} --command {path}"
    bound = sh.bind_output(rp, lost_response_retry, command, rp.leader, "session-b")
    assert bound.returncode == 0, bound.stdout + bound.stderr
    live = [b for b in bh.live_bindings(rp) if b["session_id"] == "session-b"]
    assert len(live) == 1 and live[0]["attempt"] == 2
    replayed = apply(rp, body, path)
    assert replayed.stdout == first.stdout
    rebound = sh.bind_output(rp, replayed, command, rp.leader, "session-b")
    assert rebound.returncode == 0, rebound.stdout + rebound.stderr
    assert len(sh.of_type(rp, body["run"], "attempt.reserved")) == 2
    # Read-only result queries do not emit binding hints.
    receipt = sh.report(first)["receipt"]
    queried = sh.af(rp, "continue", "--run", body["run"], "--resolve-command", receipt["command_id"])
    assert "binding_takeover:" not in queried.stdout
    # A forged hint cannot transfer ownership without the stored command.
    hint = json.loads(sh.lines(first)["continue_receipt"])
    hint["command_id"] = lf.run_id(999)
    forged_text = first.stdout.replace(sh.lines(first)["continue_receipt"], json.dumps(hint))
    forged = subprocess.CompletedProcess(first.args, 0, forged_text, "")
    denied = sh.bind_output(rp, forged, command, rp.leader, "session-c")
    assert denied.returncode == 2, denied.stdout + denied.stderr
    assert not any(b["session_id"] == "session-c" for b in bh.live_bindings(rp))
    # Replaying an older receipt never authorizes the next attempt's owner.
    fresh, _ = request(rp, body, "takeover", number=2)
    latest = apply(rp, body, fresh)
    assert latest.returncode == 0, latest.stdout + latest.stderr
    stale = apply(rp, body, path)
    assert stale.stdout == first.stdout
    denied = sh.bind_output(rp, stale, command, rp.leader, "session-c")
    assert denied.returncode == 2, denied.stdout + denied.stderr
    latest_command = f"af continue --worktree {body['ws']['name']} --command {fresh}"
    assert sh.bind_output(rp, latest, latest_command, rp.leader, "session-d").returncode == 0


def test_missing_takeover_selector_and_kit_mismatch_are_rejected_without_observation(af_bin, tmp_path):
    import graph_helpers as gh

    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, _ = request(rp, body, "takeover")
    before = sh.ledger_path(rp, body["run"]).read_bytes()
    rejected = sh.af(rp, "continue", "--run", body["run"], "--command", str(path), extra_env=HOST)
    assert rejected.returncode == 2 and sh.report(rejected)["state"] == "rejected"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == before
    rows = gh.strip(sh.records(rp, body["run"]))
    rows[0]["payload"]["kit_version"] = "1.9.0"
    changed = lf.ledger_bytes(lf.seal(body["run"], rows))
    sh.ledger_path(rp, body["run"]).write_bytes(changed)
    path, _ = request(rp, body, "takeover")
    rejected = apply(rp, body, path)
    assert rejected.returncode == 2 and sh.report(rejected)["state"] == "rejected"
    assert sh.ledger_path(rp, body["run"]).read_bytes() == changed


def test_codex_unreported_post_binds_only_with_verified_command_receipt(af_bin, tmp_path):
    import conformance_ld as cl

    rp = sh.setup(af_bin, tmp_path, install_args=("--hosts", "codex"))
    body, _ = sh.ok_start(rp)
    sh.af(rp, "continue", "--run", body["run"], extra_env=HOST)
    path, _ = request(rp, body, "takeover")
    done = apply(rp, body, path)
    assert done.returncode == 0, done.stdout + done.stderr
    command = f"af continue --worktree {body['ws']['name']} --command {path}"

    def bind(text):
        data = cl.payload("codex/post_tool_use.json", {"SESSION": cl.SESSION, "HOME": str(rp.home),
            "CWD": str(sh.ws_of(body)), "COMMAND": command, "STDOUT": text})
        return cl.run_hook(rp, "bind-host-worktree", "codex", data, sh.ws_of(body))

    marker = sh.lines(done)["continue_receipt"]
    bind(done.stdout.replace("continue_receipt: " + marker + "\n", ""))
    assert cl.live_count_run(rp, body["run"]) == 0
    assert bind(done.stdout).returncode == 0
    assert cl.live_count_run(rp, body["run"]) == 1


def test_runtime_replaced_while_observing_never_writes_the_old_directory(af_bin, tmp_path):
    import os
    import shutil
    import time

    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    path, _ = request(rp, body, "takeover")
    barrier = rp.tmp / "barrier"
    barrier.mkdir()
    proc = subprocess.Popen([str(rp.binary), "continue", "--worktree", body["ws"]["name"], "--command", str(path)],
                            cwd=rp.leader, env=ih.env(rp.home, {**HOST, "AF_TEST_COMMAND_BARRIER": str(barrier)}),
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        deadline = time.monotonic() + 10
        while not (barrier / "ready").exists():
            assert proc.poll() is None and time.monotonic() < deadline, "command did not reach barrier"
            time.sleep(0.01)
        run_dir = sh.ledger_path(rp, body["run"]).parent
        original = run_dir.with_name("original-runtime")
        replacement = run_dir.with_name("replacement-runtime")
        shutil.copytree(run_dir, replacement)
        # A valid replacement, not a broken lock anchor that would make the
        # reproduction fail before the vulnerable directory-handle reuse.
        (replacement / "ledger.lock.anchor").unlink()
        os.link(replacement / "ledger.lock", replacement / "ledger.lock.anchor")
        run_dir.rename(original)
        replacement.rename(run_dir)
        (barrier / "release").touch()
        out, err = proc.communicate(timeout=15)
        assert proc.returncode == 2 and json.loads(out.splitlines()[0])["state"] == "rejected", out + err
        assert "runtime_replaced" in out
        for directory in (original, run_dir):
            rows = lf.read_records(directory / "ledger.jsonl")
            assert not any(r["type"] == "command.applied" for r in rows)
            assert sum(r["type"] == "attempt.reserved" for r in rows) == 1
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.communicate(timeout=10)


def _board_row(rp, run):
    result = sh.af(rp, "status", "--board", "--run", run, extra_env=HOST)
    assert result.returncode == 0, result.stdout + result.stderr
    [row] = sh.report(result)["runs"]
    return row, result.stdout


def _owned(af_bin, tmp_path, session="sess-owner"):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    command = f"af continue --run {run}"
    bound = sh.bind_output(rp, sh.af(rp, "continue", "--run", run, cwd=ws), command, ws, session)
    assert bound.returncode == 0, bound.stderr
    return rp, body, run, ws


def _session_start(rp, ws, session, source):
    return bh.hook(rp, "session-render", {"session_id": session, "cwd": str(ws), "hook_event_name": "SessionStart",
                                          "source": source, "transcript_path": str(rp.tmp / "t.jsonl")}, cwd=ws)


def test_board_owner_session_id_follows_the_live_binding_through_a_takeover(af_bin, tmp_path):
    """원장 #86·#232 — 유지(소유 이전은 attempt 회전으로만, 옛 토큰은 바로 무효) — 설계 §32.x(2027-01-02, agentflow-desk#5193)."""
    rp, body, run, ws = _owned(af_bin, tmp_path)
    row, text = _board_row(rp, run)
    assert row["owner_session_id"] == "sess-owner"
    old = sh.attempt_token(rp, run)
    assert sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": old}).stdout
    assert old not in text and "nonce" not in text and "transcript_path" not in text and "bindings.jsonl" not in text
    assert row["owner_session_id"].find("/") == -1

    assert sh.af(rp, "continue", "--run", run, cwd=ws).returncode == 0
    attempts = len(sh.of_type(rp, run, "attempt.reserved"))
    path, _ = request(rp, body, "takeover")
    applied = apply(rp, body, path)
    assert applied.returncode == 0, applied.stdout + applied.stderr
    assert _board_row(rp, run)[0]["owner_session_id"] is None
    assert sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": old}).stdout == ""

    replay = apply(rp, body, path)
    command = f"af continue --worktree {body['ws']['name']} --command {path}"
    bound = sh.bind_output(rp, replay, command, ws, "sess-next")
    assert bound.returncode == 0, bound.stderr
    assert _board_row(rp, run)[0]["owner_session_id"] == "sess-next"
    assert len(sh.of_type(rp, run, "attempt.reserved")) == attempts + 1


def test_board_owner_session_id_is_null_without_a_live_binding(af_bin, tmp_path):
    """원장 #232 — 유지 — 설계 §32.x(2027-01-02, agentflow-desk#5193)."""
    rp, body, _ = setup(af_bin, tmp_path, "takeover")
    row, _ = _board_row(rp, body["run"])
    assert "owner_session_id" in row and row["owner_session_id"] is None


@pytest.mark.parametrize("collected", [False, True])
def test_board_owner_session_id_is_null_once_the_session_was_resumed(af_bin, tmp_path, collected):
    """원장 #181 — 유지 — 설계 §32.x(2027-01-02, agentflow-desk#5193): 사람이 다시 연 세션은 끝난 세션으로 보이지 않는다."""
    rp, _, run, ws = _owned(af_bin, tmp_path)
    assert _session_start(rp, ws, "sess-owner", "compact").returncode == 0
    assert _board_row(rp, run)[0]["owner_session_id"] == "sess-owner"
    assert _session_start(rp, ws, "sess-owner", "resume").returncode == 0
    if collected:
        assert sh.af(rp, "continue", "--run", run, cwd=ws).returncode == 0
        assert any(r["payload"]["cause"] == "resume" for r in sh.of_type(rp, run, "session.generation"))
        (ws / ".agent-flow-scratch" / "renders.jsonl").unlink()
    assert _board_row(rp, run)[0]["owner_session_id"] is None


def test_board_owner_session_id_is_null_when_the_resume_record_is_unreadable(af_bin, tmp_path):
    """원장 해당 없음 — 설계 §32.x(2027-01-02, agentflow-desk#5193): 확인하지 못하면 값을 내지 않는다."""
    rp, _, run, ws = _owned(af_bin, tmp_path)
    spool = ws / ".agent-flow-scratch" / "renders.jsonl"
    spool.unlink()
    spool.symlink_to(rp.tmp / "elsewhere")
    assert _board_row(rp, run)[0]["owner_session_id"] is None


@pytest.mark.parametrize("session", [SECRET, "/Users/someone/session", "a" * 129, "sess owner", ".."],
                         ids=["secret", "path", "too_long", "space", "dots"])
def test_board_never_shows_a_secret_or_path_shaped_owner_session_id(af_bin, tmp_path, session):
    """원장 해당 없음 — 설계 §13(d)·§32.x(2027-01-02, agentflow-desk#5193)."""
    rp, _, run, _ = _owned(af_bin, tmp_path, session)
    assert any(b["session_id"] == session for b in bh.bindings(rp))
    row, text = _board_row(rp, run)
    assert row["owner_session_id"] is None and session not in text


@pytest.mark.parametrize("after_observation", [False, True])
def test_a_resume_between_the_board_read_and_the_takeover_supersedes_it(af_bin, tmp_path, after_observation):
    """원장 #86 — 유지 — 설계 §32.x(2027-01-02, agentflow-desk#5193): 확인한 뒤 사람이 세션을 다시 열면 이어받기는 아무것도 바꾸지 않는다."""
    rp, body, run, ws = _owned(af_bin, tmp_path)
    assert sh.af(rp, "continue", "--run", run, cwd=ws).returncode == 0
    path, _ = request(rp, body, "takeover")
    assert _board_row(rp, run)[0]["owner_session_id"] == "sess-owner"
    attempts = len(sh.of_type(rp, run, "attempt.reserved"))
    if after_observation:
        barrier = rp.tmp / "barrier"
        barrier.mkdir()
        with ThreadPoolExecutor(1) as pool:
            pending = pool.submit(sh.af, rp, "continue", "--worktree", body["ws"]["name"], "--command", str(path),
                                  extra_env={**HOST, "AF_TEST_COMMAND_BARRIER": str(barrier)})
            while not (barrier / "ready").exists():
                assert not pending.done(), pending.result().stdout
            assert _session_start(rp, ws, "sess-owner", "resume").returncode == 0
            (barrier / "release").touch()
            stale = pending.result()
        assert "resumed after observation" in stale.stdout
    else:
        assert _session_start(rp, ws, "sess-owner", "resume").returncode == 0
        stale = apply(rp, body, path)
    assert stale.returncode == 2 and sh.report(stale)["state"] == "superseded", stale.stdout
    assert len(sh.of_type(rp, run, "attempt.reserved")) == attempts
    assert _board_row(rp, run)[0]["owner_session_id"] is None
