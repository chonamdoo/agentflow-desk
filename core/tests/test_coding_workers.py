"""The coding worker of a run (design §8.4) through the installed af binary."""
from __future__ import annotations

import hashlib
import json
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf
import managed_helpers as mh
import start_helpers as sh

FIELDS = {"id", "attached", "managed", "transport", "enabled", "unattended_start", "backend", "pinned",
          "live_gate", "measured", "usd_expected", "resume"}
ATTACHED_DEFAULT = {"provider": "claude", "path": "attached", "model": None, "model_origin": "provider_default"}


def providers(rp) -> dict[str, dict]:
    result = sh.af(rp, "providers", "--json")
    assert result.returncode == 0, result.stdout + result.stderr
    body = json.loads(result.stdout)
    assert body["format"] == "af-providers/1"
    return {row["id"]: row for row in body["providers"]}


def board_worker(rp, run: str) -> dict | None:
    result = sh.af(rp, "status", "--board")
    assert result.returncode == 0, result.stdout + result.stderr
    return next(row for row in json.loads(result.stdout)["runs"] if row["run"] == run)["worker"]


def set_capabilities(rp, capabilities: list[str]) -> None:
    path = ih.kit_dir(rp.leader) / "kit.json"
    record = json.loads(path.read_text(encoding="utf-8"))
    record["kit"]["capabilities"] = capabilities
    path.write_text(json.dumps(record), encoding="utf-8")


def test_providers_reports_values_and_records_nothing(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    before = sh.residue(rp)
    rows = providers(rp)
    assert list(rows) == ["claude", "codex", "agy"]
    assert all(set(row) == FIELDS for row in rows.values()), rows
    assert [row["enabled"] for row in rows.values()] == [True, True, False]
    assert [row["pinned"] for row in rows.values()] == [False, False, False]
    assert rows["agy"]["unattended_start"] == "none" and rows["agy"]["live_gate"] is True
    assert sh.residue(rp) == before
    assert not (sh.state_root(rp) / "tools.lock.json").exists()


def test_pinned_is_true_only_while_the_recorded_digest_matches(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    tool = sh.write(tmp_path / "provider", mh.PROVIDER)
    tool.chmod(0o755)
    resolved = sh.af(rp, "tools", "resolve", "--af", str(rp.binary), "--claude", str(tool),
                     "--codex", str(tool))
    assert resolved.returncode == 0, resolved.stdout + resolved.stderr
    assert providers(rp)["codex"]["pinned"] is True
    lock = sh.state_root(rp) / "tools.lock.json"
    record = json.loads(lock.read_text(encoding="utf-8"))
    record["providers"]["codex"]["sha256"] = "0" * 64
    lock.write_text(json.dumps(record), encoding="utf-8")
    assert providers(rp)["codex"]["pinned"] is False


@pytest.mark.parametrize(("args", "composition", "worker"), [
    ((), sh.COMPOSITION, ATTACHED_DEFAULT),
    (("--provider", "codex"), sh.COMPOSITION, {**ATTACHED_DEFAULT, "provider": "codex"}),
    (("--model", "worker=claude-sonnet-5-5"), sh.COMPOSITION,
     {**ATTACHED_DEFAULT, "model": "claude-sonnet-5-5", "model_origin": "requested"}),
    (("--provider", "codex", "--exec-arg", "-m", "--exec-arg", "gpt-6.1-sol"), sh.COMPOSITION,
     {"provider": "codex", "path": "attached", "model": "gpt-6.1-sol", "model_origin": "requested"}),
    (("--managed", "--provider", "codex"), "core-stage1",
     {**ATTACHED_DEFAULT, "provider": "codex", "path": "managed"}),
    (("--managed", "--model", "worker=codex:lumen"), "core-stage1",
     {"provider": "codex", "path": "managed", "model": "lumen", "model_origin": "requested"}),
    (("--managed", "--provider", "codex"), "orchestrate@1", {**ATTACHED_DEFAULT, "provider": "codex"}),
    (("--managed", "--provider", "codex", "--model", "worker=codex:lumen"), "core-stage1",
     {"provider": "codex", "path": "managed", "model": "lumen", "model_origin": "requested"}),
], ids=["default", "provider", "model", "session-model", "managed-default-model", "managed-model", "managed-fan-out",
        "managed-provider-model"])
def test_start_records_the_worker_and_the_board_repeats_it(af_bin: Path, tmp_path: Path, args, composition, worker):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, *args, "--profile", "generic", "--spec", str(sh.spec_file(rp)), composition=composition)
    assert sh.one(rp, body["run"], "run.created")["worker"] == worker
    assert board_worker(rp, body["run"]) == worker


@pytest.mark.parametrize(("args", "code"), [
    (("--managed", "--provider", "claude", "--model", "worker=codex:gpt-6.1-sol"), "provider_model_mismatch"),
    (("--provider", "codex", "--model", "worker=claude-sonnet-5-5"), "provider_model_mismatch"),
    (("--managed", "--provider", "agy"), "invalid_provider"),
    (("--provider", "agy"), "invalid_provider"),
    (("--managed", "--provider", "codex", "--model", "worker=qwen3:8b"), "unknown_model"),
], ids=["managed-mismatch", "attached-mismatch", "managed-disabled", "attached-disabled", "managed-colon-name"])
def test_a_refused_worker_leaves_nothing_behind(af_bin: Path, tmp_path: Path, args, code):
    rp = sh.setup(af_bin, tmp_path)
    before = sh.residue(rp)
    result = sh.start(rp, *args, "--profile", "generic", composition="core-stage1")
    assert result.returncode == 2, result.stdout + result.stderr
    assert code in result.stdout + result.stderr
    assert sh.residue(rp) == before


def test_a_start_that_names_no_provider_takes_the_default_inside_a_codex_terminal(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--profile", "generic", "--spec", str(sh.spec_file(rp)),
                          extra_env={"CODEX_THREAD_ID": "0199-codex-thread"})
    assert sh.one(rp, body["run"], "run.created")["worker"] == ATTACHED_DEFAULT


def test_a_run_of_an_earlier_kit_keeps_reading(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    ledger = lf.write_run(rp.common, lf.run_id(1), lf.base_run())
    before = ledger.read_bytes()
    assert board_worker(rp, lf.run_id(1)) is None
    assert ledger.read_bytes() == before


def test_a_kit_without_the_capability_answers_no_providers(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    capabilities = ih.kit_json(rp.leader)["kit"]["capabilities"]
    assert capabilities == ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5", "afdesk/10", "afdesk/12", "selected-input/1"]
    set_capabilities(rp, [c for c in capabilities if c != "afdesk/10"])
    for binary in (rp.binary, af_bin):
        result = sh.af(rp, "providers", "--json", binary=binary)
        assert result.returncode == 78, result.stdout + result.stderr
        assert "afdesk/10" in result.stderr and result.stdout == ""


MANAGED = ("--managed", "--profile", "generic", "--provider", "codex")


def test_a_retry_of_a_recorded_start_needs_no_new_capability(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    args = (*MANAGED, "--spec", str(sh.spec_file(rp)), "--origin", "card:retry", "--request-id")
    first = sh.start(rp, *args, "0192f3a4-5b6c-7000-8000-000000000121", composition="core-stage1")
    assert first.returncode == 0, first.stdout + first.stderr
    set_capabilities(rp, ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"])
    before = sh.residue(rp)
    retry = sh.start(rp, *args, "0192f3a4-5b6c-7000-8000-000000000121", composition="core-stage1", binary=af_bin)
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert before["runs"][0] in retry.stdout
    fresh = sh.start(rp, *args, "0192f3a4-5b6c-7000-8000-000000000122", composition="core-stage1", binary=af_bin)
    assert fresh.returncode == 78, fresh.stdout + fresh.stderr
    assert sh.residue(rp) == before


def append_to_recorded_start(rp, words: list[str]) -> None:
    path = rp.common / "agent-flow" / "control.jsonl"
    prev, lines = lf.GENESIS, []
    for line in path.read_bytes().splitlines():
        record = json.loads(line)
        record.pop("hash")
        if record["type"] == "start.requested":
            record["payload"]["start_args"] += words
        record["prev_hash"] = prev
        prev = hashlib.sha256(lf.canonical(record)).hexdigest()
        lines.append(lf.canonical({**record, "hash": prev}) + b"\n")
    path.write_bytes(b"".join(lines))


def test_a_retry_returns_the_run_an_earlier_kit_recorded_with_a_mismatched_worker(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    args = (*MANAGED, "--spec", str(sh.spec_file(rp)), "--origin", "card:mismatch",
            "--request-id", "0192f3a4-5b6c-7000-8000-000000000131")
    first = sh.start(rp, *args, composition="core-stage1")
    assert first.returncode == 0, first.stdout + first.stderr
    words = ["--model", "worker=claude:claude-sonnet-5-5"]
    append_to_recorded_start(rp, words)
    before = sh.residue(rp)
    retry = sh.start(rp, *args, *words, composition="core-stage1")
    assert retry.returncode == 0, retry.stdout + retry.stderr
    assert before["runs"][0] in retry.stdout
    assert sh.residue(rp) == before


@pytest.mark.parametrize("args", [MANAGED, ("--managed", "--profile", "generic", "--model", "worker=codex:lumen")],
                         ids=["default-model", "model-without-digit"])
def test_the_kit_of_another_repository_refuses_a_start_it_cannot_record(af_bin: Path, tmp_path: Path, args):
    caller = sh.setup(af_bin, tmp_path / "caller")
    target = sh.setup(af_bin, tmp_path / "target")
    set_capabilities(target, ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"])
    before = sh.residue(target)
    result = sh.start(target, *args, "--spec", str(sh.spec_file(target)), composition="core-stage1",
                      binary=caller.binary)
    assert result.returncode == 78 and "afdesk/10" in result.stderr, result.stdout + result.stderr
    assert sh.residue(target) == before


def test_managed_worker_runs_the_provider_default_model(af_bin: Path, tmp_path: Path):
    program = mh.FINISH.replace(
        'git("add", "result.txt")',
        'Path("argv.json").write_text(json.dumps(sys.argv[1:]))\ngit("add", "result.txt", "argv.json")', 1)
    rp, body = mh.setup(af_bin, tmp_path, program, worker=("--provider", "codex"))
    other = sh.af(rp, "run-tasks", "--run", body["run"], "--provider", "claude")
    assert other.returncode == 2 and "does not match the worker recorded at start" in other.stderr, other
    assert mh.records(rp, body, "managed.allocated") == []

    result = mh.finish(mh.start(rp, body))
    argv = json.loads(subprocess.check_output(
        ["git", "--git-dir", str(rp.common), "show", f"{result['candidate']}:argv.json"], text=True))
    assert "--model" not in argv, argv
    started = mh.records(rp, body, "managed.started")[0]["payload"]
    assert started["provider"] == "codex" and started["model_requested"] is None
    calls = [r["payload"] for r in mh.records(rp, body, "cost.call") if r["payload"]["kind"] == "worker"]
    assert calls and all(c["usd_expected"] is False and c["usd"] is None for c in calls), calls
    cost = json.loads(sh.af(rp, "cost", "--run", body["run"]).stdout)
    missing = {g["key"]: (g["usd_missing"], g["usd_missing_unexpected"]) for g in cost["groups"]}
    assert missing == {"worker": (1, 0), "host": (1, 1)}, missing
