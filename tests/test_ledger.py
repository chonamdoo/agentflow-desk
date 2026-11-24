"""Ledger core guards (design §4.3 INV-1·2·6·8, §5, §6 `replay`/`continue`, §20.2 PR 2).

The guards build ledgers with ``ledger_fixture`` (the §5 format, written
without the implementation) and observe ``af replay --run <id>`` (read-only
Decision column) and ``af continue --run <id>`` (the only command that
appends in this stage; it records ``run.blocked`` when ``next()`` blocks).
"""

from __future__ import annotations

import copy
import fcntl
import hashlib
import json
import os
import random
import shutil
import subprocess
import time
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf


# --- helpers -------------------------------------------------------------------

def _env(home: Path, extra: dict | None = None) -> dict:
    env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    env.update(extra or {})
    return env


def _af(af_bin: Path, cwd: Path, *args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run([str(af_bin), *args], cwd=cwd, env=env or _env(cwd), capture_output=True,
                          text=True, timeout=60, check=False)


def _replay(af_bin: Path, repo: Path, run: str, **kw) -> tuple[int, dict | None, str]:
    result = _af(af_bin, kw.pop("cwd", repo), "replay", "--run", run, **kw)
    body = json.loads(result.stdout) if result.stdout.strip() else None
    return result.returncode, body, result.stdout


def _continue(af_bin: Path, cwd: Path, run: str) -> subprocess.CompletedProcess[str]:
    return _af(af_bin, cwd, "continue", "--run", run)


def _common(repo: Path) -> Path:
    return repo / ".git"


def _blocked(reason: str, **detail) -> dict:
    out = {"decision": "blocked", "reason": reason}
    out.update(detail)
    return out


def _decisions(body: dict) -> list[dict]:
    return [row["decision"] for row in body["rows"]]


def _tree_state(root: Path) -> dict[str, tuple[int, bytes | None, int]]:
    state = {}
    for path in sorted(root.rglob("*")):
        st = path.lstat()
        data = path.read_bytes() if path.is_file() and not path.is_symlink() else None
        state[path.relative_to(root).as_posix()] = (st.st_mode, data, st.st_mtime_ns)
    return state


PROVIDER_BLOCKED_RUN = lf.base_run() + [lf.provider_error("c1", "overloaded")]
PROVIDER_BLOCKED = _blocked("provider_unavailable", category="overloaded", retry_after=30, exhausted=False)


@pytest.fixture
def repo(tmp_path: Path, af_bin: Path) -> Path:
    # design §14.1 v2.10.4: replay/continue need an installation (fixture prep only).
    return ih.install_repo(af_bin, tmp_path / "repo")


# --- corruption never reads as empty ---------------------------------------------

def _line_ops():
    def drop_newline(lines):
        return b"\n".join(lines)

    def torn_tail(lines):
        return b"\n".join(lines) + b"\n" + lines[-1][: len(lines[-1]) // 2]

    def garbage_line(lines):
        return b"\n".join(lines[:3] + [b"not json"] + lines[3:]) + b"\n"

    def blank_line(lines):
        return b"\n".join(lines[:2] + [b""] + lines[2:]) + b"\n"

    def non_canonical_spacing(lines):
        first = json.loads(lines[0])
        return b"\n".join([json.dumps(first, sort_keys=True).encode()] + lines[1:]) + b"\n"

    def crlf(lines):
        return b"\r\n".join(lines) + b"\r\n"

    def bom(lines):
        return b"\xef\xbb\xbf" + b"\n".join(lines) + b"\n"

    def nul_bytes(lines):
        return b"\n".join(lines) + b"\n\0\0\0\n"

    def duplicate_key(lines):
        text = lines[1].decode()
        return b"\n".join(lines[:1] + [text.replace('{"actor"', '{"actor":{"kind":"controller"},"actor"', 1).encode()]
                          + lines[2:]) + b"\n"

    return {
        "empty_file": lambda lines: b"",
        "only_newline": lambda lines: b"\n",
        "missing_final_newline": drop_newline,
        "torn_tail": torn_tail,
        "garbage_line": garbage_line,
        "blank_line": blank_line,
        "non_canonical_spacing": non_canonical_spacing,
        "crlf": crlf,
        "bom": bom,
        "nul_bytes": nul_bytes,
        "duplicate_key": duplicate_key,
    }


def _takeover_rerender(rerendered: str) -> list[dict]:
    """A work render, a take-over attempt rotation and the new attempt's render (`continue --take-over`
    reserves attempt 2 with `cause: takeover`; the next `continue` renders that attempt to
    `<invocation>-<attempt>.md`). The renders carry the work channel `continue` records (`stdout_path`,
    `offered`). The second render names `rerendered` (`i3`: the entered work invocation)."""

    def render(invocation: str, attempt: int) -> dict:
        record = lf.render_emitted(invocation, attempt)
        record["payload"].update({"placement": "stdout_path", "channel": "stdout_path", "delivery": "offered",
                                  "render_ref": {"path": f"runs/x/render/{invocation}-{attempt}.md",
                                                 "sha256": lf.DIGEST}})
        return record

    rotated = lf.attempt_reserved("t1", 2, cause="takeover")
    rotated["payload"]["supersedes_attempt"] = 1
    return [render("i3", 1), rotated, render(rerendered, 2)]


def _record_ops():
    """Mutations of sealed records that are re-sealed, so only the schema can catch them."""

    def unknown_type(records):
        records[3]["type"] = "node.teleported"

    def unknown_envelope_field(records):
        records[2]["extra"] = 1

    def unknown_payload_field(records):
        records[8]["payload"]["surprise"] = True

    def missing_payload_field(records):
        del records[8]["payload"]["nonce"]

    def wrong_type(records):
        records[8]["payload"]["attempt"] = "1"

    def first_is_not_run_created(records):
        records.insert(0, records.pop(1))

    def second_run_created(records):
        records.append(copy.deepcopy(records[0]))

    def foreign_run_id(records):
        records[4]["run"] = lf.run_id(999)

    def schema_zero(records):
        records[5]["schema"] = 0

    def schema_missing(records):
        del records[5]["schema"]

    def payload_not_object(records):
        records[5]["payload"] = []

    def unknown_enum_value(records):
        records[8]["payload"]["cause"] = "magic"

    def dangling_invocation(records):
        # The take-over re-render pair of `_takeover_rerender`, with the second render naming `i4`, an
        # invocation no `node.entered`/`edge.taken` of the ledger ever entered (an internal reference that points
        # at nothing). Its control (`_assert_the_takeover_rerender_of_an_entered_invocation_is_valid`) is the same
        # ledger, record for record and line for line, with the second render naming the entered `i3`.
        # Every field has the right shape, and the chain is re-sealed.
        assert all("i4" not in (r["payload"].get("invocation"), r["payload"].get("to_invocation")) for r in records)
        records[-1:-1] = [{**r, "run": records[0]["run"]} for r in _takeover_rerender("i4")]

    return {fn.__name__: fn for fn in (
        unknown_type, unknown_envelope_field, unknown_payload_field, missing_payload_field, wrong_type,
        first_is_not_run_created, second_run_created, foreign_run_id, schema_zero, schema_missing,
        payload_not_object, unknown_enum_value, dangling_invocation)}


def _chain_ops():
    """Edits made without re-sealing: the hash chain must catch them (INV-6)."""

    def delete_middle(lines):
        return lines[:3] + lines[4:]

    def modify_payload(lines):
        record = json.loads(lines[6])
        record["payload"]["attempt"] = 2
        return lines[:6] + [lf.canonical(record)] + lines[7:]

    def modify_and_rehash_one(lines):
        record = json.loads(lines[4])
        record["payload"]["key"] = "other"
        record.pop("hash")
        record["hash"] = hashlib.sha256(lf.canonical(record)).hexdigest()
        return lines[:4] + [lf.canonical(record)] + lines[5:]

    def swap_lines(lines):
        return lines[:3] + [lines[4], lines[3]] + lines[5:]

    def duplicate_line(lines):
        return lines[:5] + [lines[4]] + lines[5:]

    def seq_gap(lines):
        record = json.loads(lines[5])
        record["seq"] = 99
        record.pop("hash")
        record["hash"] = hashlib.sha256(lf.canonical(record)).hexdigest()
        return lines[:5] + [lf.canonical(record)]

    def wrong_genesis(lines):
        record = json.loads(lines[0])
        record["prev_hash"] = "1" * 64
        record.pop("hash")
        record["hash"] = hashlib.sha256(lf.canonical(record)).hexdigest()
        return [lf.canonical(record)] + lines[1:]

    return {fn.__name__: fn for fn in (
        delete_middle, modify_payload, modify_and_rehash_one, swap_lines, duplicate_line, seq_gap, wrong_genesis)}


def _assert_corrupt_and_untouched(af_bin, repo, run, ledger, before, line=None):
    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 2, stdout
    assert body["final"] == _blocked("ledger_corrupt")
    assert body["error"]["kind"] == "ledger_corrupt"
    if line is not None:
        # the damage is reported where it is (the 1-based line of the offending record), not elsewhere
        assert body["error"]["line"] == line, body["error"]
    assert body["verdict"] == "unverifiable"
    assert '"runs":[]' not in stdout.replace(" ", "")
    assert body["final"]["decision"] != "wait"
    for row in body["rows"]:
        assert row["decision"] != _blocked("ledger_corrupt")

    result = _continue(af_bin, repo, run)
    assert result.returncode == 2, result.stderr
    out = json.loads(result.stdout)
    assert out["decision"] == _blocked("ledger_corrupt")
    assert out["appended"] == []
    assert ledger.read_bytes() == before
    # nothing af made (a bundle copy, when the fixture pinned one, is the fixture's)
    assert sorted(p.name for p in ledger.parent.iterdir() if p.name != "bundle") == ["ledger.jsonl"]


@pytest.mark.parametrize("case", sorted(_line_ops()))
def test_ledger_corruption_never_reads_as_empty(af_bin: Path, repo: Path, case: str):
    """원장 #237 — 유지(ledger 몫: 무효 상태를 pre-entry·빈 상태로 흡수하지 않고 쓰기 0; #239 동일; `status` 표면은 `test_observability.py::test_status_watch_reports_a_damaged_ledger_with_rc_2`, 설계 §5 guard).

    Byte-level damage to the ledger yields ``blocked(ledger_corrupt)`` from
    both ``replay`` and ``continue``; nothing is appended or created and the
    run is never reported as empty.
    """
    run = lf.run_id(1)
    ledger = lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
    lines = ledger.read_bytes().splitlines()
    ledger.write_bytes(_line_ops()[case](lines))
    _assert_corrupt_and_untouched(af_bin, repo, run, ledger, ledger.read_bytes())


@pytest.mark.parametrize("case", sorted(_record_ops()))
def test_unknown_or_malformed_records_are_corruption_not_defaults(af_bin: Path, repo: Path, case: str):
    """원장 해당 없음 — 설계 §5(serde `deny_unknown_fields`, schema 1 레코드 전수)·G-P15: 미지 타입·키·누락 필드는 기본값이 아니라 손상.

    The records are re-sealed after the edit, so the chain is intact and only
    the closed schema (and, for `dangling_invocation`, the references between
    records) can reject them; the error names the offending record's line.
    """
    run = lf.run_id(1)
    records = lf.seal(run, PROVIDER_BLOCKED_RUN)
    _record_ops()[case](records)
    resealed = _reseal_keep_run(records)
    ledger = lf.run_dir(_common(repo), run) / "ledger.jsonl"
    ledger.parent.mkdir(parents=True, mode=0o700)
    ledger.write_bytes(lf.ledger_bytes(resealed))
    line = None
    if case == "dangling_invocation":
        line = 1 + next(i for i, r in enumerate(resealed)
                        if r["type"] == "render.emitted" and r["payload"]["invocation"] == "i4")
        _assert_the_takeover_rerender_of_an_entered_invocation_is_valid(af_bin, repo, line)
    _assert_corrupt_and_untouched(af_bin, repo, run, ledger, ledger.read_bytes(), line=line)


def _assert_the_takeover_rerender_of_an_entered_invocation_is_valid(af_bin, repo, line):
    """The matched control of `dangling_invocation`: the same records at the same lines, except that the
    second render names the entered `i3`. It is a valid ledger, so only the dangling reference can make the
    other one corrupt."""
    run = lf.run_id(2)
    records = PROVIDER_BLOCKED_RUN[:-1] + _takeover_rerender("i3") + [PROVIDER_BLOCKED_RUN[-1]]
    assert records[line - 1]["type"] == "render.emitted" and records[line - 1]["payload"]["invocation"] == "i3"
    lf.write_run(_common(repo), run, records)
    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 0 and body["verdict"] == "reproduced" and body["error"] is None, stdout


def _reseal_keep_run(records: list[dict]) -> list[dict]:
    prev = lf.GENESIS
    out = []
    for seq, record in enumerate(records, start=1):
        item = {k: v for k, v in record.items() if k not in ("seq", "prev_hash", "hash")}
        item["seq"] = seq
        item["prev_hash"] = prev
        item["hash"] = hashlib.sha256(lf.canonical(item)).hexdigest()
        prev = item["hash"]
        out.append(item)
    return out


@pytest.mark.parametrize("case", sorted(_chain_ops()))
def test_hash_chain_rejects_middle_deletion_and_modification(af_bin: Path, repo: Path, case: str):
    """원장 해당 없음 — 설계 §4.3 INV-6: append-only, 각 레코드 `prev_hash`; 중간 삭제·수정·순서 변경은 검증 실패."""
    run = lf.run_id(1)
    ledger = lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
    lines = ledger.read_bytes().splitlines()
    ledger.write_bytes(b"\n".join(_chain_ops()[case](lines)) + b"\n")
    _assert_corrupt_and_untouched(af_bin, repo, run, ledger, ledger.read_bytes())


def test_unsupported_schema_is_schema_ahead_and_never_empty(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5 스키마 버전: 상위 schema 레코드 → `blocked(schema_ahead)`, 빈 상태로 읽지 않고 쓰기 0."""
    run = lf.run_id(1)
    records = list(PROVIDER_BLOCKED_RUN)
    future = lf.rec("node.teleported", {"anything": {"goes": True}})
    future["schema"] = 2
    records.append(future)
    ledger = lf.write_run(_common(repo), run, records)
    before = ledger.read_bytes()

    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 2, stdout
    assert body["final"] == _blocked("schema_ahead")
    assert body["error"]["kind"] == "schema_ahead"
    assert len(body["rows"]) == len(records) - 1
    assert body["rows"][-1]["decision"] == PROVIDER_BLOCKED

    result = _continue(af_bin, repo, run)
    assert result.returncode == 2
    assert json.loads(result.stdout)["decision"] == _blocked("schema_ahead")
    assert ledger.read_bytes() == before


# --- INV-1 / INV-2 -----------------------------------------------------------------

def _purity_fixture() -> list[dict]:
    return (lf.base_run() + lf.conversation_records()
            + [lf.provider_error("c1"), lf.run_blocked("provider_unavailable", category="overloaded",
                                                        retry_after=30, exhausted=False),
               lf.cost_call("c2"), lf.evidence_tree(lf.SHA_B, ["src/a.py"]),
               lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED},
                      who=lf.actor("agent", host="claude", session_id="sess-1"))])


def test_next_is_pure_under_conversation_records(af_bin: Path, tmp_path: Path):
    """원장 #180 — 유지(ambient GIT_DIR 무시; 설계 §4.3 INV-1·INV-2 midrun r1 guard): 대화 레코드를 섞은 fixture를 100회 재생 → 같은 Decision 열.

    Every replay varies the environment (TZ, locale, HOME, random variables,
    a ``git`` on PATH that leaves a marker), the working directory (root,
    subdirectory, linked worktree) and the git state (a different checkout
    holding a byte-identical ledger). Output bytes never change, ``git`` is
    never executed and nothing under the repository changes.
    """
    run = lf.run_id(7)
    records = _purity_fixture()
    first = ih.install_repo(af_bin, tmp_path / "first")
    (first / "sub" / "dir").mkdir(parents=True)
    lf.write_run(_common(first), run, records)
    linked = tmp_path / "linked"
    lf.git(first, "worktree", "add", "-q", "--detach", str(linked))

    second = lf.make_repo(tmp_path / "second")
    lf.git(second, "-c", "user.name=x", "-c", "user.email=x@e", "commit", "-q", "--allow-empty", "-m", "other")
    ih.install_repo(af_bin, second)
    lf.write_run(_common(second), run, records)

    fakebin = tmp_path / "fakebin"
    fakebin.mkdir()
    marker = tmp_path / "git-was-called"
    (fakebin / "git").write_text(f"#!/bin/sh\ntouch {marker}\nexit 1\n")
    os.chmod(fakebin / "git", 0o755)

    before = _tree_state(first / ".git" / "agent-flow")
    rng = random.Random(20261027)
    cwds = [first, first / "sub" / "dir", linked, second]
    outputs = set()
    for i in range(100):
        env = _env(tmp_path / f"home{i % 3}", {
            "TZ": rng.choice(["UTC", "Asia/Seoul", "America/Los_Angeles", "Pacific/Kiritimati"]),
            "LANG": rng.choice(["C", "ko_KR.UTF-8", "en_US.UTF-8"]),
            "PATH": f"{fakebin}:/usr/bin:/bin",
            "AF_RANDOM": str(rng.random()),
            "GIT_DIR": str(tmp_path / "nowhere"),
            "SOURCE_DATE_EPOCH": str(rng.randrange(0, 2**31)),
        })
        result = _af(af_bin, cwds[i % len(cwds)], "replay", "--run", run, env=env)
        assert result.returncode in (0, 2), result.stderr
        outputs.add(result.stdout)
    assert len(outputs) == 1
    assert not marker.exists()
    assert _tree_state(first / ".git" / "agent-flow") == before
    body = json.loads(outputs.pop())
    assert body["records"] == len(records)
    assert body["final"] == {"decision": "wait", "on": "run_aborted"}


def test_replay_is_read_only_and_writes_no_records(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 `replay`(쓰기 0·관측 0·모델 호출 0; midrun r1 `test_read_only_verbs_write_no_records`의 replay 몫).

    ``replay`` writes nothing under the runtime root (no lock file, no
    record, no mtime change) and nothing in the checkout.
    """
    run = lf.run_id(1)
    lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
    before_root = _tree_state(_common(repo) / "agent-flow")
    before_tree = lf.git(repo, "status", "--porcelain", "--ignored")
    for _ in range(3):
        code, body, _ = _replay(af_bin, repo, run)
        assert code == 0
        assert body["final"] == PROVIDER_BLOCKED
    assert _tree_state(_common(repo) / "agent-flow") == before_root
    assert lf.git(repo, "status", "--porcelain", "--ignored") == before_tree


# --- replay ----------------------------------------------------------------------

def test_replay_reproduces_the_decision_column(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 `replay --run <id>`(product-gaps G-P10): ledger를 처음부터 다시 돌려 기록된 `run.blocked` 열과 같음을 출력.

    A ledger whose ``run.blocked`` records were written by ``continue`` is
    reproduced (rc 0, every recorded row matches the recomputed Decision);
    a ledger carrying a forged but well-sealed ``run.blocked`` diverges (rc 1).
    """
    run = lf.run_id(1)
    records = lf.base_run() + [lf.provider_error("c1")]
    ledger = lf.write_run(_common(repo), run, records)
    assert _continue(af_bin, repo, run).returncode == 2
    # a second blocked episode in a new recovery generation
    sealed = lf.read_records(ledger)
    more = [lf.cost_call("c2"), lf.provider_error("c3", "rate_limit", retry_after_s=45)]
    tail = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")} for r in sealed]
    lf.write_run(_common(repo), run, tail + more)
    assert _continue(af_bin, repo, run).returncode == 2

    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 0, stdout
    assert body["verdict"] == "reproduced"
    assert body["error"] is None
    assert len(body["rows"]) == body["records"] == len(lf.read_records(ledger))
    assert [row["seq"] for row in body["rows"]] == list(range(1, body["records"] + 1))
    assert [c["recorded"] for c in body["checked"]] == [
        PROVIDER_BLOCKED,
        _blocked("provider_unavailable", category="rate_limit", retry_after=45, exhausted=False),
    ]
    assert all(c["match"] and c["recorded"] == c["recomputed"] for c in body["checked"])
    assert body["final"] == body["rows"][-1]["decision"]

    forged = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
              for r in lf.read_records(ledger)]
    forged.append(lf.run_blocked("attempt_cap"))
    lf.write_run(_common(repo), run, forged)
    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 1, stdout
    assert body["verdict"] == "diverged"
    assert body["checked"][-1]["match"] is False
    assert body["checked"][-1]["recorded"] == _blocked("attempt_cap")


def _host_variants() -> dict:
    def strip_host(record: dict, host: str | None, version: str | None, session: str | None, grade):
        record = copy.deepcopy(record)
        actor = record["actor"]
        for key, value in (("host", host), ("host_version", version), ("session_id", session),
                           ("agent_id", None if host is None else "agent-x")):
            actor[key] = value
        if record["type"] == "run.created":
            hc = record["payload"]["host_compat"]
            hc.update({"host": host or "generic", "registered": host is not None, "observed": host,
                       "grade": grade, "last_verified_version": version})
        if record["type"] == "evidence.command":
            record["payload"]["source"] = "hook" if host else "runner"
            record["payload"]["actor"]["session"] = session
            record["payload"]["host_reported_success"] = None
        return record

    return {
        "claude": lambda r: strip_host(r, "claude", "2.1.0", "sess-1", "full"),
        "codex": lambda r: strip_host(r, "codex", "0.9.1", "thread-9", "partial"),
        "generic_no_hooks": lambda r: strip_host(r, None, None, None, None),
    }


def test_decision_is_independent_of_host_adapter(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-2 부기(R12 multi r1): `actor.host*`·`host_compat`·`worker.started.host*`·`evidence.command(source=hook)`를 치환해도 같은 Decision 열."""
    base = (lf.base_run(stacks=[lf.stack("api", "api"), lf.stack("web", "web")], verify_stacks="affected")
            + [lf.evidence_command(["pytest", "-q"], None), lf.evidence_command(["pytest"], 1),
               lf.provider_error("c1"), lf.cost_call("c2"), *lf.to_verify(lf.SHA_B, ["web/x.ts"]),
               lf.task_failed("t1", 1, "max_turns")])
    columns = {}
    for i, (name, variant) in enumerate(sorted(_host_variants().items())):
        run = lf.run_id(100 + i)
        lf.write_run(_common(repo), run, [variant(r) for r in base])
        code, body, _ = _replay(af_bin, repo, run)
        assert code == 0
        columns[name] = _decisions(body)
    assert len({json.dumps(c) for c in columns.values()}) == 1
    assert columns["claude"][-1] == {"decision": "verify", "sha": lf.SHA_B, "stacks": ["web"]}


# --- INV-8 -----------------------------------------------------------------------

def test_other_run_corruption_never_changes_this_runs_decision(af_bin: Path, repo: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-8(R13 multi r1 T8 fixture): run B의 손상·lock 점유가 run A의 Decision·append를 바꾸지 않는다."""
    common = _common(repo)
    run_a, run_b = lf.run_id(1), lf.run_id(2)
    lf.write_run(common, run_a, PROVIDER_BLOCKED_RUN)
    ledger_b = lf.write_run(common, run_b, lf.base_run())
    _, reference, _ = _replay(af_bin, repo, run_a)

    def garbage():
        ledger_b.write_bytes(b"\0garbage\n")

    def symlink_to_a():
        ledger_b.unlink()
        ledger_b.symlink_to(lf.run_dir(common, run_a) / "ledger.jsonl")

    def unreadable_dir():
        os.chmod(ledger_b.parent, 0)

    def schema_ahead():
        records = lf.base_run()
        records[-1]["schema"] = 2
        lf.write_run(common, run_b, records)

    for damage in (garbage, symlink_to_a, schema_ahead, unreadable_dir):
        if ledger_b.is_symlink():
            ledger_b.unlink()
        lf.write_run(common, run_b, lf.base_run())
        damage()
        _, body, _ = _replay(af_bin, repo, run_a)
        assert body == reference, damage.__name__
        os.chmod(ledger_b.parent, 0o700)

    lock_b = lf.make_lock(lf.run_dir(common, run_b))
    with open(lock_b, "r+b") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        result = _continue(af_bin, repo, run_a)
    assert result.returncode == 2, result.stderr
    assert json.loads(result.stdout)["appended"] == [len(PROVIDER_BLOCKED_RUN) + 1]
    _, after, _ = _replay(af_bin, repo, run_a)
    assert after["verdict"] == "reproduced"
    assert after["final"] == reference["final"]


# --- CAS -------------------------------------------------------------------------

def _spawn_continues(af_bin: Path, cwds: list[Path], run: str) -> list[subprocess.CompletedProcess]:
    procs = [subprocess.Popen([str(af_bin), "continue", "--run", run], cwd=cwd, env=_env(cwd),
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for cwd in cwds]
    results = []
    for proc in procs:
        out, err = proc.communicate(timeout=60)
        results.append(subprocess.CompletedProcess(proc.args, proc.returncode, out, err))
    return results


def _assert_one_blocked_record(af_bin, repo, run, ledger, base_len, results):
    records = lf.read_records(ledger)
    assert len(records) == base_len + 1
    assert records[-1]["type"] == "run.blocked"
    assert {"decision": "blocked", **records[-1]["payload"]} == PROVIDER_BLOCKED
    appended = [json.loads(r.stdout.splitlines()[0])["appended"] for r in results]
    assert sorted(appended, key=len) == [[]] * (len(results) - 1) + [[base_len + 1]]
    code, body, _ = _replay(af_bin, repo, run)
    assert code == 0 and body["verdict"] == "reproduced"
    for result in results:
        assert result.returncode == 2, result.stderr
        assert json.loads(result.stdout.splitlines()[0])["decision"] == body["final"]


def test_two_continues_append_once_via_cas(af_bin: Path, repo: Path):
    """원장 #124 — 유지(run ledger 쓰기는 run lock 하나로 직렬화; #226 동일 — PID 회수 없이 잠긴 fd만 인정, `append(record, expected_prev_hash)` CAS, 설계 §5). #38 — 유지(continue 출력 == replay 재계산; 진입점 판정 일치의 ledger 몫).

    Two simultaneous ``continue`` calls that compute the same blocked
    Decision append exactly one ``run.blocked``; the loser recomputes from the
    new tail and appends nothing. Repeated to make the race likely.
    """
    for i in range(10):
        run = lf.run_id(10 + i)
        ledger = lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
        results = _spawn_continues(af_bin, [repo, repo], run)
        _assert_one_blocked_record(af_bin, repo, run, ledger, len(PROVIDER_BLOCKED_RUN), results)


def test_concurrent_continues_append_one_consistent_record_set(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5 CAS·R13 multi r1 T2 oracle: `continue` ×16 동시 → 레코드 집합 == 한 번의 continue가 만들 집합, chain 유효, 각 출력 == tail 기준 재계산."""
    run_single, run_many = lf.run_id(40), lf.run_id(41)
    lf.write_run(_common(repo), run_single, PROVIDER_BLOCKED_RUN)
    ledger = lf.write_run(_common(repo), run_many, PROVIDER_BLOCKED_RUN)
    single = _continue(af_bin, repo, run_single)
    assert single.returncode == 2
    expected = [{k: v for k, v in r.items() if k not in ("ts", "run", "hash", "prev_hash")}
                for r in lf.read_records(lf.run_dir(_common(repo), run_single) / "ledger.jsonl")]

    results = _spawn_continues(af_bin, [repo] * 16, run_many)
    _assert_one_blocked_record(af_bin, repo, run_many, ledger, len(PROVIDER_BLOCKED_RUN), results)
    got = [{k: v for k, v in r.items() if k not in ("ts", "run", "hash", "prev_hash")}
           for r in lf.read_records(ledger)]
    assert got == expected


def test_continue_does_not_rerecord_the_same_blocked_decision(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 `next()`: 같은 Decision의 반복은 `run.blocked`를 재기록하지 않는다; 새 episode는 기록한다."""
    run = lf.run_id(1)
    ledger = lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
    first = _continue(af_bin, repo, run)
    second = _continue(af_bin, repo, run)
    assert json.loads(first.stdout)["appended"] == [len(PROVIDER_BLOCKED_RUN) + 1]
    assert json.loads(second.stdout)["appended"] == []
    assert len(lf.read_records(ledger)) == len(PROVIDER_BLOCKED_RUN) + 1

    unblocked = [lf.cost_call("c2")]
    base = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
            for r in lf.read_records(ledger)]
    lf.write_run(_common(repo), run, base + unblocked)
    third = _continue(af_bin, repo, run)
    assert third.returncode == 0
    # Unblocked, the work node renders once (design §8.3 render.emitted) and
    # nothing is recorded as blocked.
    types = [r["type"] for r in lf.read_records(ledger)[len(base) + 1:]]
    assert types == ["render.emitted"], types
    lf.write_run(_common(repo), run, base + unblocked + [lf.provider_error("c3")])
    fourth = _continue(af_bin, repo, run)
    assert json.loads(fourth.stdout)["appended"] == [len(base) + 3]


def _waiting_on_lock(pid: int) -> bool:
    for line in Path("/proc/locks").read_text().splitlines():
        parts = line.split()
        if "->" in parts and str(pid) in parts:
            return True
    return False


@pytest.mark.parametrize("wait_max", ["0", None])
def test_continue_recomputes_after_losing_the_cas_race(af_bin: Path, repo: Path, wait_max: str | None):
    """원장 #226 — 유지(실제로 잠긴 fd만 인정, CAS 몫 — tail이 바뀐 낡은 전이는 커밋하지 않는다; #210의 동시 approval 보존 몫은 `test_approval.py::test_concurrent_manual_spec_approvals_are_all_preserved`): lock 대기 중 tail이 바뀌면 CAS 실패 → 새 tail로 재계산.

    The guard holds the run lock, lets ``continue`` compute its Decision from
    the current tail and block on the lock, appends a record that resolves the
    provider error, then releases. ``continue`` must not write the stale
    ``run.blocked``; it recomputes from the new tail.
    """
    run = lf.run_id(1)
    common = _common(repo)
    ledger = lf.write_run(common, run, PROVIDER_BLOCKED_RUN)
    lock = lf.make_lock(lf.run_dir(common, run))
    with open(lock, "r+b") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        args = ["--wait-max", wait_max] if wait_max is not None else []
        proc = subprocess.Popen([str(af_bin), "continue", "--run", run, *args], cwd=repo, env=_env(repo),
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        deadline = time.monotonic() + 20
        if wait_max is None:
            time.sleep(1.5)
            assert proc.poll() is None, proc.communicate()
        while wait_max is not None and not _waiting_on_lock(proc.pid):
            assert proc.poll() is None, proc.communicate()
            assert time.monotonic() < deadline, "continue never waited on the run lock"
            time.sleep(0.02)
        base = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
                for r in lf.read_records(ledger)]
        tmp = ledger.with_name("guard.tmp")
        tmp.write_bytes(lf.ledger_bytes(lf.seal(run, base + [lf.cost_call("c2")])))
        os.chmod(tmp, 0o600)
        tmp.replace(ledger)
        fcntl.flock(handle, fcntl.LOCK_UN)
        out, err = proc.communicate(timeout=60)
    assert proc.returncode == 0, err
    body = json.loads(out)
    # Recomputed on the new tail: no stale run.blocked — the work node renders.
    assert body["decision"] == {"decision": "render"}
    types = [r["type"] for r in lf.read_records(ledger)]
    assert "run.blocked" not in types
    assert types[-2:] == ["cost.call", "render.emitted"]
    assert body["appended"] == [len(types)]


def test_lock_path_is_one_file_and_never_guessed(af_bin: Path, repo: Path, tmp_path: Path):
    """원장 #124 — 유지(같은 저장소의 cross-process lock은 어디서 잡든 같은 파일, common dir 해석 실패는 다른 경로로 접지 않는다; PID 회수 없음). #27·#121 — 유지(run 상태는 checkout 밖 git-private; non-repo는 `.git` 부재 증명으로만).

    ``continue`` from the leader and from a linked worktree serialise on the
    one run lock under the common dir; outside a repository or with a broken
    ``.git`` pointer the commands stop with rc 2 and create nothing. The
    linked worktree is the run's int ws (design §6 v2.10.10: a linked
    checkout that is no run's ws names no run).
    """
    run = lf.run_id(1)
    linked = tmp_path / "linked"
    lf.git(repo, "worktree", "add", "-q", "--detach", str(linked))
    # The int ws holds the run's pinned SPEC artifact (a missing one is a
    # pending observation, design §5 — not what this guard is about).
    spec = b"- S1: adds a flag (verify: test test_flag)\n"
    (linked / ".agent-flow").mkdir()
    (linked / ".agent-flow" / "spec.md").write_bytes(spec)
    base = copy.deepcopy(PROVIDER_BLOCKED_RUN[:-1])
    for r in base:
        if r["type"] == "spec.baselined":
            r["payload"]["artifact_digest"] = hashlib.sha256(spec).hexdigest()
    records = base + [
        lf.rec("ws.allocated", {"ws": f"int-{run}", "kind": "integration", "path": str(linked.resolve()),
                                "branch": f"refs/heads/int-{run}", "base_oid": lf.SHA_A,
                                "host_registrations": None}),
        PROVIDER_BLOCKED_RUN[-1],
    ]
    ledger = lf.write_run(_common(repo), run, records)
    results = _spawn_continues(af_bin, [repo, linked, repo, linked], run)
    _assert_one_blocked_record(af_bin, repo, run, ledger, len(records), results)
    lock = lf.run_dir(_common(repo), run) / "ledger.lock"
    assert lock.is_file() and lock.stat().st_mode & 0o777 == 0o600
    assert not (linked / ".git").is_dir()
    assert sorted(p.name for p in linked.iterdir()) == [".agent-flow", ".git"]
    assert sorted(p.name for p in (linked / ".agent-flow").iterdir()) == ["spec.md"]

    outside = tmp_path / "outside"
    outside.mkdir()
    broken = tmp_path / "broken"
    broken.mkdir()
    (broken / ".git").write_text(f"gitdir: {tmp_path / 'missing'}\n")
    # A `.git` directory that is not a git dir but holds a well-formed run:
    # using it would be a guess.
    lookalike = tmp_path / "lookalike"
    lf.write_run(lookalike / ".git", run, PROVIDER_BLOCKED_RUN)
    for cwd in (outside, broken, lookalike):
        before = sorted(p.name for p in cwd.iterdir())
        for verb in ("replay", "continue"):
            result = _af(af_bin, cwd, verb, "--run", run)
            assert result.returncode == 2, (cwd, verb, result.stdout)
            assert result.stdout == ""
            assert result.stderr != ""
        assert sorted(p.name for p in cwd.iterdir()) == before
    assert not (tmp_path / "missing").exists()


@pytest.mark.parametrize("args", (
    ["replay"], ["replay", "--run"], ["replay", "--run", "not-a-uuid"],
    ["replay", "--run", "0192F3A4-5B6C-7000-8000-000000000001"],
    ["replay", "--run", "0192f3a4-5b6c-4000-8000-000000000001"],
    ["replay", "--run", "../../etc"], ["continue"], ["continue", "--run", "x"],
    ["replay", "--run", "0192f3a4-5b6c-7000-8000-000000000001", "extra"],
))
def test_run_selector_accepts_only_a_full_uuidv7(af_bin: Path, repo: Path, args):
    """원장 해당 없음 — 설계 §6 `--run <id>`(전체 UUIDv7만): 형식이 아니면 rc 2, stdout 없음, 쓰기 0."""
    before = _tree_state(repo / ".git")
    result = _af(af_bin, repo, *args)
    assert result.returncode == 2
    assert result.stdout == ""
    assert _tree_state(repo / ".git") == before


def test_unknown_run_is_not_an_empty_run(af_bin: Path, repo: Path):
    """원장 #237 — 유지(없는 run을 빈·pre-entry 상태로 보고하지 않는다): 존재하지 않는 run은 rc 2·stdout 없음·생성 0."""
    run = lf.run_id(5)
    before = _tree_state(_common(repo) / "agent-flow")
    for verb in ("replay", "continue"):
        result = _af(af_bin, repo, verb, "--run", run)
        assert result.returncode == 2
        assert result.stdout == ""
    assert not lf.run_dir(_common(repo), run).exists()
    assert _tree_state(_common(repo) / "agent-flow") == before


# --- pure functions observed through replay ---------------------------------------

AFFECTED_CASES = {
    # name: (stacks, verify_stacks, changed_paths, truncated, expected)
    "policy_all_is_default": ([("api", "api", []), ("web", "web", [])], "all", ["web/a.ts"], False, ["api", "web"]),
    "touched_only": ([("api", "api", []), ("web", "web", [])], "affected", ["web/a.ts"], False, ["web"]),
    "reverse_dependency_closure": (
        [("shared", "libs/shared", []), ("web", "web", ["shared"]), ("app", "app", ["web"]), ("api", "api", [])],
        "affected", ["libs/shared/x.py"], False, ["shared", "web", "app"]),
    "gates_always_joins": ([("api", "api", []), ("lint", "tools", [], True)], "affected", ["api/x"], False,
                           ["api", "lint"]),
    "unclassified_path_is_all": ([("api", "api", []), ("web", "web", [])], "affected", ["README.md", "api/x"], False,
                                 ["api", "web"]),
    "root_dot_does_not_classify": ([("root", ".", []), ("web", "web", [])], "affected", ["setup.cfg"], False,
                                   ["root", "web"]),
    "empty_touched_is_all": ([("api", "api", []), ("web", "web", [])], "affected", [], False, ["api", "web"]),
    "truncated_is_all": ([("api", "api", []), ("web", "web", [])], "affected", ["web/a.ts"], True, ["api", "web"]),
    "prefix_is_not_containment": ([("api", "api", []), ("web", "web", [])], "affected", ["apix/a", "web/a"], False,
                                  ["api", "web"]),
    "exact_root_path": ([("api", "api", []), ("web", "web", [])], "affected", ["api"], False, ["api"]),
}


def _stacks(spec):
    return [lf.stack(sid, root, depends_on=deps, gates_always=bool(rest and rest[0]))
            for sid, root, deps, *rest in spec]


@pytest.mark.parametrize("case", sorted(AFFECTED_CASES))
def test_affected_stacks_is_a_pure_function_of_pinned_stacks_and_changed_paths(af_bin: Path, repo: Path, case):
    """원장 해당 없음 — 설계 §9 R15 K-P4·INV-1: 영향 스택 집합은 pin × `changed_paths`의 순수 함수(#130·#138 gate phase 계약은 `test_stop_gate.py`).

    The verify stack set is ``affected(bundle.pinned.profile.stacks[],
    evidence.tree.changed_paths[])`` (reverse dependency closure; unclassified,
    empty or truncated → all; policy default all) and nothing else: unrelated
    records, host fields and record timestamps do not move it.
    """
    spec, verify_stacks, changed, truncated, expected = AFFECTED_CASES[case]
    pinned = _stacks(spec)
    records = lf.base_run(stacks=pinned, verify_stacks=verify_stacks) + lf.to_verify(
        lf.SHA_B, changed, truncated=truncated)
    run = lf.run_id(1)
    lf.write_run(_common(repo), run, records)
    _, body, _ = _replay(af_bin, repo, run)
    assert body["final"] == {"decision": "verify", "sha": lf.SHA_B, "stacks": expected}

    noisy = []
    for i, record in enumerate(records):
        record = copy.deepcopy(record)
        record["ts"] = f"2030-01-{(i % 28) + 1:02d}T12:00:00Z"
        record["actor"]["host"] = "codex"
        noisy.append(record)
        if record["type"] == "worker.started":
            noisy.append(lf.evidence_command(["make", "test"], 0))
            noisy.append(lf.cost_call("cx"))
    run2 = lf.run_id(2)
    lf.write_run(_common(repo), run2, noisy)
    _, body2, _ = _replay(af_bin, repo, run2)
    assert body2["final"] == body["final"]

    verified = records + [lf.evidence_verify(lf.SHA_B)]
    run3 = lf.run_id(3)
    lf.write_run(_common(repo), run3, verified)
    _, body3, _ = _replay(af_bin, repo, run3)
    assert body3["final"]["decision"] != "verify"


def test_provider_error_does_not_consume_attempt_or_round_and_generation_is_ledger_derived(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 해소 표·product-gaps G-P1: provider 장애는 attempt·round 비소비, 재시도 횟수는 `(invocation, slot, recovery_generation)`별 ledger 계산.

    * Non-consuming categories block with ``provider_unavailable`` and never
      with ``attempt_cap`` even at ``max_attempts: 1``; consuming categories
      (``context_limit``…) do not block on their own.
    * Retries are counted from the ledger: ``exhausted`` flips after
      ``provider_retry.max`` errors in one generation; ``run.blocked`` records
      written by plain ``continue`` do not reset the count; the first
      successful observation starts a new generation; a
      ``policy.override{provider_retry.max}`` fact lifts the limit.
    """
    common = _common(repo)

    def final(records, n):
        run = lf.run_id(n)
        lf.write_run(common, run, records)
        code, body, stdout = _replay(af_bin, repo, run)
        assert code == 0, stdout
        return body["final"]

    base = lf.base_run(max_attempts=1)
    errors = [lf.provider_error(f"c{i}", "overloaded") for i in range(1, 5)]
    assert final(base + errors[:1], 1) == _blocked("provider_unavailable", category="overloaded",
                                                   retry_after=30, exhausted=False)
    assert final(base + errors[:2], 2)["retry_after"] == 120
    assert final(base + errors[:3], 3) == _blocked("provider_unavailable", category="overloaded",
                                                   retry_after=600, exhausted=False)
    assert final(base + errors[:4], 4) == _blocked("provider_unavailable", category="overloaded",
                                                   retry_after=600, exhausted=True)

    interleaved = list(base)
    for i, error in enumerate(errors):
        interleaved += [error, lf.run_blocked("provider_unavailable", category="overloaded",
                                             retry_after=[30, 120, 600, 600][i], exhausted=i == 3)]
    assert final(interleaved, 5)["exhausted"] is True

    new_generation = base + errors + [lf.cost_call("ok1"), lf.provider_error("c9", "server_error")]
    assert final(new_generation, 6) == _blocked("provider_unavailable", category="server_error",
                                                retry_after=30, exhausted=False)
    resolved = base + errors + [lf.cost_call("ok1")]
    assert final(resolved, 7)["decision"] != "blocked"

    override = base + errors + [lf.policy_override("provider_retry.max", 5)]
    assert final(override, 8)["exhausted"] is False

    # Provider retries keep attempt 1 and do not count toward max_attempts.
    retried = base + [lf.provider_error("c1"), lf.attempt_reserved("t1", 1, cause="provider_retry", nonce="r"),
                      lf.provider_error("c2"), lf.attempt_reserved("t1", 1, cause="provider_retry", nonce="s"),
                      lf.cost_call("ok"), lf.task_failed("t1", 1, "max_turns")]
    assert final(retried, 9)["decision"] != "blocked"
    capped = retried + [lf.attempt_reserved("t1", 2, cause="retry"), lf.task_failed("t1", 2, "max_turns")]
    assert final(capped, 10) == _blocked("attempt_cap")

    for category in ("context_limit", "max_output_tokens", "invalid_output"):
        assert final(base + [lf.provider_error("cz", category)], 11)["decision"] != "blocked"

    reviewer = base + [lf.provider_error("r1", "rate_limit", kind="reviewer", retry_after_s=7, task=None,
                                         attempt=None), lf.cost_call("w1")]
    assert final(reviewer, 12) == _blocked("provider_unavailable", category="rate_limit", retry_after=7,
                                           exhausted=False)


# --- G-P3: one closed failure taxonomy ----------------------------------------------

TAXONOMY = {
    "blocked_reason": [
        "budget", "budget_unknown", "timeout", "unknown_unresolved", "schema_ahead", "bundle_invalid", "io",
        "ledger_corrupt", "drift_unmeasured", "review_cap", "review_unavailable", "plan_revs_exhausted",
        "gate_unavailable", "leader_head_drift", "leader_status_drift", "repo_metadata_tampered",
        "hook_integrity", "claim_missing", "cross_repo_scope", "attempt_cap", "rework_cap", "graph_fuel",
        "graph_declared", "approval_unavailable", "done_unmet", "verify_invalid", "revision_cap",
        "render_overflow", "provider_unavailable", "schema_error_cap", "exec_unavailable", "ci_repair_cap",
    ],
    "worker_exited_cause": [
        "completed", "max_turns", "budget", "signal", "provider_error", "context_limit",
        "structured_output_missing", "cancelled", "unknown",
    ],
    "provider_error_category": [
        "rate_limit", "spend_cap", "overloaded", "server_error", "timeout", "model_not_found", "auth",
        "context_limit", "max_output_tokens", "response_incomplete", "invalid_output", "unknown",
    ],
    "plan_rejected_reason": [
        "schema_invalid", "unassigned_criteria", "bad_depends_on", "write_scope", "max_tasks",
        "stale_spec_rev", "no_change", "render_budget", "secret_shaped",
    ],
    "task_unknown_reason": ["exit_unobserved", "owner_dead", "liveness_unavailable", "cancelled", "provider_error"],
}

BLOCKED_DETAIL = {
    "leader_head_drift": {"kind": "non_ff"},
    "graph_declared": {"node": "verify", "key": "error"},
    "done_unmet": {"missing": ["S1"]},
    "render_overflow": {"sections": ["skills"], "est_tokens": 9000, "max": 8000},
    "provider_unavailable": {"category": "overloaded", "retry_after": None, "exhausted": False},
    "schema_error_cap": {"count": 11, "max": 10},
}


def _taxonomy_record(family: str, value: str) -> dict:
    if family == "blocked_reason":
        return lf.run_blocked(value, **BLOCKED_DETAIL.get(value, {}))
    if family == "worker_exited_cause":
        return lf.worker_exited("t1", 1, value)
    if family == "provider_error_category":
        return lf.provider_error("cq", value)
    if family == "task_unknown_reason":
        return lf.task_unknown("t1", 1, value)
    return lf.rec("plan.rejected", {"reason": value, "errors": [{"path": "$.tasks", "expected": "array",
                                                                 "got": "object"}]})


@pytest.mark.parametrize("family", sorted(TAXONOMY))
def test_failure_taxonomy_enums_are_closed(af_bin: Path, repo: Path, family: str):
    """원장 해당 없음 — 설계 §12 실패 분류표 하나(product-gaps G-P3)·§6 blocked enum: 각 enum 값은 기록 가능하고 그 밖의 값은 손상이다."""
    common = _common(repo)
    for i, value in enumerate(TAXONOMY[family]):
        run = lf.run_id(1000 + i)
        lf.write_run(common, run, lf.base_run() + [_taxonomy_record(family, value)])
        code, body, stdout = _replay(af_bin, repo, run)
        assert body["error"] is None, (value, stdout)
    for bogus in ("verify_fail", "Overloaded", "other", ""):
        run = lf.run_id(2000)
        ledger = lf.write_run(common, run, lf.base_run() + [_taxonomy_record(family, bogus)])
        _assert_corrupt_and_untouched(af_bin, repo, run, ledger, ledger.read_bytes())
        shutil.rmtree(ledger.parent)


# --- review fixes (PR 2 review: Opus H1·M1–M3, Codex 1–6; design v2.10 §32.2) ------------

def _strip(records: list[dict], kind: str) -> list[dict]:
    return [r for r in records if r["type"] != kind]


def _final(af_bin: Path, repo: Path, records: list[dict], n: int = 1) -> tuple[int, dict]:
    run = lf.run_id(n)
    lf.write_run(_common(repo), run, records)
    code, body, stdout = _replay(af_bin, repo, run)
    assert body is not None, stdout
    return code, body


@pytest.mark.parametrize("case", ["no_policy_pin", "no_bundle_pin", "two_policy_pins", "two_bundle_pins"])
def test_missing_or_duplicate_pins_block_as_bundle_invalid(af_bin: Path, repo: Path, case: str):
    """원장 해당 없음 — 설계 §4.3 INV-1·INV-2(policy = ledger에 pin된 값): pin 0건·2건 이상은 `blocked(bundle_invalid)`이고 kit 기본값·빈 스택으로 채우지 않는다."""
    records = lf.base_run() + lf.to_verify(lf.SHA_B, ["a.py"])
    if case == "no_policy_pin":
        records = _strip(records, "policy.pinned")
    elif case == "no_bundle_pin":
        records = _strip(records, "bundle.pinned")
    elif case == "two_policy_pins":
        records.insert(3, lf.policy_pinned(max_attempts=9))
    else:
        records.insert(3, lf.bundle_pinned([lf.stack("other", "other")]))
    code, body = _final(af_bin, repo, records)
    assert body["error"] is None
    assert body["final"] == _blocked("bundle_invalid")
    assert all(row["decision"].get("decision") != "verify" for row in body["rows"])


@pytest.mark.parametrize("key", ["max_attempts", "provider_retry", "max_node_invocations", "changed_paths_max"])
def test_policy_pin_without_a_required_key_is_corruption(af_bin: Path, repo: Path, key: str):
    """원장 해당 없음 — 설계 §5 최소 payload `policy.pinned`(PR 2 키 10개는 필수; `x|null`은 키 필수): 빠진 키를 kit 기본값으로 읽지 않는다."""
    records = lf.base_run()
    pinned = lf.policy_pinned(max_node_invocations=None)
    del pinned["payload"][key]
    records[1] = pinned
    code, body = _final(af_bin, repo, records)
    assert code == 2
    assert body["final"] == _blocked("ledger_corrupt")


def test_policy_pin_accepts_the_later_policy_keys_without_changing_the_decision(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5 `policy.pinned`: 나중 키(`max_schema_errors`·`attempt`·`render`·`stale_*`·`model`)가 있는 pin도 손상이 아니고 Decision은 같다."""
    records = lf.base_run() + [lf.provider_error("c1")]
    _, plain = _final(af_bin, repo, records, 1)
    later = lf.policy_pinned(max_schema_errors=10, attempt={"max_turns": 60, "budget_usd": None},
                             render={"max_tokens": 8000}, stale_run_days=14, stale_lock_min_age_s=30,
                             model={"fallback": "forbid"})
    records[1] = later
    _, extended = _final(af_bin, repo, records, 2)
    assert extended["error"] is None
    assert extended["final"] == plain["final"] == PROVIDER_BLOCKED


@pytest.mark.parametrize("pin", [{"model": {"fallback": "refuse"}}, {"model": {"fallback": None}},
                                 {"model": {}}, {"attempt": {"max_turns": 60}},
                                 {"verify": {"rerun_on_fail": 1, "stacks": "all"}}])
def test_policy_pin_later_keys_are_closed(af_bin: Path, repo: Path, pin: dict):
    """원장 해당 없음 — 설계 §5 `policy.pinned` 키 전수(PR 6)·§31 `policy.model.fallback: forbid`(1a 유일값): 닫힌 enum 밖 값·부분 객체·미지 키는 손상."""
    records = lf.base_run()
    records[1] = lf.policy_pinned(**pin)
    code, body = _final(af_bin, repo, records)
    assert code == 2
    assert body["final"] == _blocked("ledger_corrupt")


def test_schema_ahead_is_judged_before_the_hash_rules(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5 스키마 버전: 상위 schema 레코드는 hash·canonical 규칙이 달라도 `schema_ahead`(손상 아님)."""
    run = lf.run_id(1)
    sealed = lf.seal(run, PROVIDER_BLOCKED_RUN)
    future = {"schema": 2, "seq": len(sealed) + 1, "run": run, "type": "x.y", "hash": "sha3:zz",
              "prev_hash": "other-rule"}
    ledger = lf.run_dir(_common(repo), run) / "ledger.jsonl"
    ledger.parent.mkdir(parents=True, mode=0o700)
    ledger.write_bytes(lf.ledger_bytes(sealed) + json.dumps(future, indent=1).replace("\n", " ").encode() + b"\n")
    code, body, stdout = _replay(af_bin, repo, run)
    assert code == 2, stdout
    assert body["final"] == _blocked("schema_ahead")
    assert body["error"]["kind"] == "schema_ahead"


def test_verify_receipt_whose_tree_hash_differs_from_the_target_is_never_adopted(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-5: `tree_hash` ≠ 대상 sha인 evidence는 매핑에 쓰지 않는다(green·fail receipt만 결정 입력)."""
    base = lf.base_run() + lf.to_verify(lf.SHA_B, ["a.py"])
    want = {"decision": "verify", "sha": lf.SHA_B, "stacks": ["default"]}
    for i, noise in enumerate([lf.evidence_verify(lf.SHA_B, tree_hash=lf.SHA_A),
                               lf.evidence_verify(lf.SHA_A),
                               lf.evidence_verify(lf.SHA_B, "incomplete")]):
        _, body = _final(af_bin, repo, base + [noise], 10 + i)
        assert body["final"] == want, noise
    _, body = _final(af_bin, repo, base + [lf.evidence_verify(lf.SHA_B)], 20)
    assert body["final"]["decision"] != "verify"


def test_verify_outcomes_that_are_not_route_keys_block_without_consuming(af_bin: Path, repo: Path):
    """원장 #382 — 유지(실행 불가 필수 gate는 `blocked(gate_unavailable)`) + 설계 §9 bracket·G-P10: `invalid(checkout_changed)` → `blocked(verify_invalid)`, `invalid(metadata_changed)` → `blocked(repo_metadata_tampered)`, `error` → `core-stage1` `@blocked`(`graph_declared{verify, error}`) — 전부 next()가 ledger에서만 계산하고 attempt를 소비하지 않는다."""
    base = lf.base_run() + lf.to_verify(lf.SHA_B, ["a.py"])

    def outcome(result, reason=None, sha=lf.SHA_B):
        record = lf.evidence_verify(sha, result)
        record["payload"]["reason"] = reason
        record["payload"]["stack_id"] = "default"
        return record

    cases = [
        (outcome("unavailable", "gate_unavailable"), _blocked("gate_unavailable")),
        (outcome("invalid", "checkout_changed"), _blocked("verify_invalid")),
        (outcome("invalid", "metadata_changed"), _blocked("repo_metadata_tampered")),
        (outcome("error", "timeout"), _blocked("graph_declared", node="verify", key="error")),
    ]
    for i, (record, want) in enumerate(cases):
        _, body = _final(af_bin, repo, base + [record], 30 + i)
        assert body["final"] == want, record
        # A later green for the same sha settles it; a pre-record re-opens the verify.
        _, settled = _final(af_bin, repo, base + [record, outcome("green")], 40 + i)
        assert settled["final"]["decision"] != "blocked"
        _, reopened = _final(af_bin, repo, base + [record, outcome("incomplete")], 50 + i)
        assert reopened["final"]["decision"] == "verify"
    # A dirty tree is never verified.
    dirty = lf.evidence_tree(lf.SHA_C, ["a.py"])
    dirty["payload"]["clean"] = False
    _, body = _final(af_bin, repo, lf.base_run() + [dirty], 60)
    assert body["final"]["decision"] != "verify"


def _random_run(rng: random.Random) -> list[dict]:
    records = lf.base_run()
    attempt = 1
    for _ in range(rng.randrange(3, 12)):
        pick = rng.randrange(6)
        if pick == 0:
            records.append(lf.provider_error(f"e{rng.randrange(99)}", rng.choice(["overloaded", "rate_limit"]),
                                             attempt=attempt))
        elif pick == 1:
            records.append(lf.cost_call(f"s{rng.randrange(99)}", attempt=attempt))
        elif pick == 2:
            records.append(lf.evidence_tree(rng.choice([lf.SHA_B, lf.SHA_C]), ["src/x.py"]))
        elif pick == 3:
            records.append(lf.evidence_verify(rng.choice([lf.SHA_B, lf.SHA_C])))
        elif pick == 4:
            records.append(lf.task_failed("t1", attempt))
        else:
            attempt += 1
            records.append(lf.attempt_reserved("t1", attempt, cause="retry"))
    return records


def _noisy_column(af_bin, repo, records, noise, rng, n) -> tuple[list[dict], list[dict]]:
    noisy, keep = [], []
    for record in records:
        noisy.append(record)
        keep.append(True)
        extra = noise(noisy)
        if extra is not None and rng.random() < 0.5:
            noisy.append(extra)
            keep.append(False)
    _, clean_body = _final(af_bin, repo, records, n)
    _, noisy_body = _final(af_bin, repo, noisy, n + 1)
    noisy_col = [d for d, k in zip(_decisions(noisy_body), keep) if k]
    return _decisions(clean_body), noisy_col


def test_mismatched_tree_hash_receipts_never_change_the_decision_column_property(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-5 property(무작위 ledger 100개): 대상과 다른 `tree_hash`의 receipt를 어디에 끼워도 Decision 열이 같다."""
    rng = random.Random(5)
    for i in range(100):
        records = _random_run(rng)

        def noise(_prefix):
            return lf.evidence_verify(rng.choice([lf.SHA_B, lf.SHA_C]), "green", tree_hash=lf.SHA_A)

        clean, noisy = _noisy_column(af_bin, repo, records, noise, rng, 100 + 2 * i)
        assert noisy == clean, i


def test_superseded_attempt_observations_never_change_the_decision_column_property(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §4.3 INV-4·§4.2 fencing property(무작위 ledger 100개): 새 attempt 예약 뒤 도착한 이전 attempt의 장애·실패·종료·비용 관측은 Decision을 바꾸지 않는다."""
    rng = random.Random(4)

    def stale(prefix):
        latest = max((r["payload"]["attempt"] for r in prefix if r["type"] == "attempt.reserved"), default=1)
        if latest < 2:
            return None
        old = rng.randrange(1, latest)
        return rng.choice([lf.provider_error(f"x{old}", "overloaded", attempt=old),
                           lf.task_failed("t1", old), lf.worker_exited("t1", old),
                           lf.cost_call(f"y{old}", attempt=old)])

    for i in range(100):
        records = _random_run(rng)
        clean, noisy = _noisy_column(af_bin, repo, records, stale, rng, 400 + 2 * i)
        assert noisy == clean, i


def test_provider_error_of_a_left_invocation_does_not_block_the_next_one(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 해소 표(v2.10 §32.2 (6)): slot은 `(활성 invocation, kind, task)` — 떠난 invocation의 장애는 다음 invocation을 막지 않는다."""
    base = lf.base_run() + [lf.provider_error("c1"), lf.edge_taken("i3", "exited", "verify", "i4")]
    _, body = _final(af_bin, repo, base, 1)
    assert body["final"]["decision"] != "blocked"
    _, body = _final(af_bin, repo, base + [lf.provider_error("r1", "rate_limit", kind="reviewer", task=None,
                                                               attempt=None)], 2)
    assert body["final"] == _blocked("provider_unavailable", category="rate_limit", retry_after=30,
                                     exhausted=False)


def test_only_an_observation_of_the_same_slot_after_the_error_resolves_it(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 해소 표(v2.10 §32.2 (6))·G-P1: 다른 invocation·이전 attempt·장애 전에 spawn된 호출의 늦은 관측은 해소가 아니다."""
    blocked = lf.base_run() + [lf.provider_error("c2")]
    _, body = _final(af_bin, repo, blocked + [lf.cost_call("c1", node_invocation="i2")], 1)
    assert body["final"] == PROVIDER_BLOCKED

    before = lf.base_run() + [lf.cost_call("c1", status="incomplete"), lf.provider_error("c2"),
                              lf.cost_call("c1")]
    _, body = _final(af_bin, repo, before, 2)
    assert body["final"] == PROVIDER_BLOCKED

    older = lf.base_run() + [lf.attempt_reserved("t1", 2, cause="retry"),
                             lf.provider_error("c3", attempt=2), lf.worker_exited("t1", 1)]
    _, body = _final(af_bin, repo, older, 3)
    assert body["final"] == PROVIDER_BLOCKED

    retried = blocked + [lf.cost_call("c4", status="incomplete"), lf.cost_call("c4", node_invocation="i3")]
    _, body = _final(af_bin, repo, retried, 4)
    assert body["final"]["decision"] != "blocked"


def test_v2_10_schema_additions_are_recorded_and_required(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5·§32.2(v2.10): `ws.lock_cleared`·`spec.observed.secret_shaped`·`effective_digest`·`policy.override{authorized_by?}`·`render.emitted`/`edge.taken`의 `kit_version`·host `cost.call{model_requested: null}`은 기록 가능하고 필수 필드 부재는 손상."""
    good = lf.base_run() + lf.conversation_records() + [
        lf.ws_lock_cleared(), lf.render_emitted(), lf.policy_override("provider_retry.max", 4),
        lf.policy_override("provider_retry.max", 5, effective=False, authorized=False),
        lf.cost_call("h1", kind="host", status="observed_from_transcript", model_requested=None),
        lf.task_unknown("t1", 1, "owner_dead"),
    ]
    _, body = _final(af_bin, repo, good, 1)
    assert body["error"] is None, body

    def drop(kind, key, nested=None):
        records = copy.deepcopy(good)
        for record in records:
            if record["type"] == kind:
                target = record["payload"][nested] if nested else record["payload"]
                del target[key]
                return records
        raise AssertionError(kind)

    for i, records in enumerate([drop("spec.observed", "secret_shaped"), drop("render.emitted", "kit_version"),
                                 drop("edge.taken", "kit_version"),
                                 drop("bundle.pinned", "effective_digest", "profile"),
                                 drop("ws.lock_cleared", "age_s")]):
        _, body = _final(af_bin, repo, records, 10 + i)
        assert body["final"] == _blocked("ledger_corrupt"), i


def test_fifo_ledger_fails_fast_without_waiting_for_a_writer(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §5 저장 primitive(regular file만 읽는다): writer 없는 FIFO ledger에서 `replay`·`continue`가 대기하지 않고 rc≠0으로 끝난다."""
    run = lf.run_id(1)
    directory = lf.run_dir(_common(repo), run)
    directory.mkdir(parents=True, mode=0o700)
    os.mkfifo(directory / "ledger.jsonl", 0o600)
    for verb in ("replay", "continue"):
        start = time.monotonic()
        try:
            result = subprocess.run([str(af_bin), verb, "--run", run], cwd=repo, env=_env(repo),
                                    capture_output=True, text=True, timeout=5, check=False)
        except subprocess.TimeoutExpired:
            pytest.fail(f"{verb} waited on a FIFO ledger")
        assert time.monotonic() - start < 5
        assert result.returncode != 0
    assert sorted(p.name for p in directory.iterdir()) == ["ledger.jsonl"]


def test_replay_names_the_running_and_the_pinned_kit_version(af_bin: Path, repo: Path):
    """원장 해당 없음 — 설계 §6 `replay`(실행 kit과 pin `kit_version` 병기, v2.10)."""
    from release_helpers import workspace_version

    records = [lf.run_created(kit_version="2.0.0-alpha.0"), *lf.base_run()[1:]]
    _, body = _final(af_bin, repo, records)
    root = Path(__file__).resolve().parent.parent
    assert body["kit_version"] == {"running": workspace_version(root), "pinned": "2.0.0-alpha.0"}
    assert body["kit_version"]["running"] != body["kit_version"]["pinned"]


def _replace_lock(directory: Path, how: str) -> None:
    lock = directory / "ledger.lock"
    if how == "delete_and_recreate":
        lock.unlink()
        lock.write_bytes(b"")
    elif how == "rename_over":
        fresh = directory / "fresh.tmp"
        fresh.write_bytes(b"")
        os.replace(fresh, lock)
    elif how == "symlink":
        target = directory / "elsewhere.lock"
        target.write_bytes(b"")
        lock.unlink()
        lock.symlink_to(target)
    elif how == "anchor_replaced":
        anchor = directory / "ledger.lock.anchor"
        anchor.unlink()
        anchor.write_bytes(b"")
    os.chmod(directory, 0o700)


@pytest.mark.parametrize("held", [False, True], ids=["idle", "old_inode_held"])
@pytest.mark.parametrize("how", ["delete_and_recreate", "rename_over", "symlink", "anchor_replaced"])
def test_replaced_run_lock_is_never_trusted(af_bin: Path, repo: Path, how: str, held: bool):
    """원장 #140 — 유지(lease는 inode 결속·교체 시 fail-closed): run lock 파일이 다른 inode로 바뀌면 `continue`는 그 lock을 믿지 않고 rc 1·쓰기 0.

    The lock inode is pinned by its hard-link anchor (`ledger.lock.anchor`)
    when `af` first creates it. After the lock is deleted and recreated,
    renamed over, symlinked or its anchor swapped — whether or not a process
    still holds the old inode — `continue` refuses to append (two names on two inodes: G44, still rc 1).
    """
    run = lf.run_id(1)
    common = _common(repo)
    ledger = lf.write_run(common, run, PROVIDER_BLOCKED_RUN)
    directory = ledger.parent
    first = _continue(af_bin, repo, run)
    assert first.returncode == 2, first.stderr
    assert (directory / "ledger.lock.anchor").samefile(directory / "ledger.lock")
    base = [{k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
            for r in lf.read_records(ledger)]
    lf.write_run(common, run, base + [lf.cost_call("c2"), lf.provider_error("c3")])
    before = ledger.read_bytes()

    old = open(directory / "ledger.lock", "r+b")
    try:
        if held:
            fcntl.flock(old, fcntl.LOCK_EX)
        _replace_lock(directory, how)
        result = _continue(af_bin, repo, run)
    finally:
        old.close()
    assert result.returncode == 1, (result.returncode, result.stdout, result.stderr)
    assert result.stdout == ""
    assert "lock" in result.stderr
    assert ledger.read_bytes() == before
    assert not [p.name for p in directory.iterdir() if p.name.startswith(".")]


@pytest.mark.parametrize("parent", ["run_dir", "runs_dir", "runtime_root"])
def test_run_lock_parent_swapped_for_a_symlink_is_never_followed(af_bin: Path, repo: Path, tmp_path: Path,
                                                                 parent: str):
    """원장 #140 — 유지(lease는 inode·부모 경로에 결속 — 교체 시 fail-closed) — 설계 §5 lock·G44: run lock의 부모(run 디렉터리·`runs/`·runtime root)를 원래 내용(같은 inode의 lock·anchor)을 가리키는 symlink로 바꾸면 `continue`는 따라가지 않는다 — rc 1·stdout 없음·원본 ledger 쓰기 0."""
    run = lf.run_id(1)
    common = _common(repo)
    ledger = lf.write_run(common, run, PROVIDER_BLOCKED_RUN)
    first = _continue(af_bin, repo, run)
    assert first.returncode == 2, first.stderr
    swapped = {"run_dir": ledger.parent, "runs_dir": ledger.parent.parent,
               "runtime_root": ledger.parent.parent.parent}[parent]
    moved = tmp_path / "moved"
    os.rename(swapped, moved)
    swapped.symlink_to(moved, target_is_directory=True)
    before = _tree_state(moved)
    result = _continue(af_bin, repo, run)
    assert result.returncode == 1, (result.returncode, result.stdout, result.stderr)
    assert result.stdout == ""
    assert result.stderr != ""
    assert _tree_state(moved) == before


@pytest.mark.parametrize("left", ["anchor_only", "lock_only"])
def test_interrupted_lock_initialization_is_resume_closed(af_bin: Path, repo: Path, left: str):
    """원장 #140 — 유지(inode 결속; 초기화 중단은 교체가 아니다 — 설계 §5 v2.10.2·§32.4·INV-9): 두 이름 중 하나만 남은 lock은 `continue`가 남은 이름에서 다시 link해 사람 조치 없이 전진한다."""
    run = lf.run_id(1)
    ledger = lf.write_run(_common(repo), run, PROVIDER_BLOCKED_RUN)
    directory = ledger.parent
    lf.make_lock(directory)
    os.unlink(directory / ("ledger.lock" if left == "anchor_only" else "ledger.lock.anchor"))
    survivor = directory / ("ledger.lock.anchor" if left == "anchor_only" else "ledger.lock")
    inode = survivor.stat().st_ino

    result = _continue(af_bin, repo, run)
    assert result.returncode == 2, result.stderr
    assert json.loads(result.stdout)["appended"] == [len(PROVIDER_BLOCKED_RUN) + 1]
    lock, anchor = directory / "ledger.lock", directory / "ledger.lock.anchor"
    assert lock.stat().st_ino == anchor.stat().st_ino == inode
    assert lock.stat().st_nlink == 2
    assert sorted(p.name for p in directory.iterdir()) == ["bundle", "commit.gate", "ledger.jsonl", "ledger.lock", "ledger.lock.anchor"]
    code, body, _ = _replay(af_bin, repo, run)
    assert code == 0 and body["verdict"] == "reproduced"


@pytest.mark.parametrize(("error_attempt", "success_attempt"), [(1, None), (None, 1), (1, 2)],
                         ids=["some_none", "none_some", "different_some"])
def test_success_with_an_unmatched_attempt_does_not_resolve_a_provider_error(
        af_bin: Path, repo: Path, error_attempt, success_attempt):
    """원장 해당 없음 — 설계 §32.2 (6)·§32.4(v2.10.2): 해소 관측의 attempt는 `Option` 전체로 비교 — 결측·불일치 관측은 성공이 아니다."""
    blocked = lf.base_run() + [lf.provider_error("c1", attempt=error_attempt)]
    _, body = _final(af_bin, repo, blocked + [lf.cost_call("c2", attempt=success_attempt)], 1)
    assert body["final"] == PROVIDER_BLOCKED
    _, body = _final(af_bin, repo, blocked + [lf.cost_call("c2", attempt=error_attempt)], 2)
    assert body["final"]["decision"] != "blocked"


def test_an_unreadable_bundle_copy_is_io_and_the_same_run_resumes(af_bin: Path, repo: Path):
    """원장 #224 — 유지(bundle 사본 상태는 fact로 기록된다) — 설계 §4.3 INV-9·§33.3(2026-10-28): `bundle.observed{state: unreadable}`(읽기 실패 — EIO·권한)는 abort-only `bundle_invalid`가 아니라 재평가형 `io`이고, 같은 run이 `bundle.observed{same}` 뒤 전진을 되찾는다; `missing|mismatch`만 `bundle_invalid`다."""
    base = lf.base_run() + lf.to_verify(lf.SHA_B, ["a.py"])
    unreadable = lf.rec("bundle.observed", {"state": "unreadable", "digest": None})
    _, body = _final(af_bin, repo, base + [unreadable], n=1)
    assert body["error"] is None, body
    assert body["final"] == _blocked("io")
    same = lf.rec("bundle.observed", {"state": "same", "digest": None})
    _, resumed = _final(af_bin, repo, base + [unreadable, same], n=2)
    assert resumed["final"].get("reason") not in ("io", "bundle_invalid"), resumed["final"]
    mismatch = lf.rec("bundle.observed", {"state": "mismatch", "digest": None})
    _, invalid = _final(af_bin, repo, base + [mismatch], n=3)
    assert invalid["final"] == _blocked("bundle_invalid")


def test_a_missing_render_copy_never_yields_a_render_decision_that_points_at_nothing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `render.emitted{render_ref{path, sha256}}`(파생 파일은 원장의 digest로 고정)·§4.3 INV-9·§14.1: 원장이 `render_ref.path`로 가리키는 run 디렉터리 사본이 없을 때 `continue`가 rc 0 `render` Decision으로 존재하지 않는 경로를 알려 주면 안 된다.

    A real run is rendered at its work node (`render.emitted` recorded, copy
    written). The copy is deleted. `continue` is run four times, alternately
    without and with the attempt token (the token makes it print the render's
    `path`/`sha256`). Each call either answers rc 0 `render` and then the
    recorded copy exists again with the bytes of the recorded `render_digest`
    (and, for token calls, the printed `path`/`sha256` name it), or refuses with
    rc != 0 and a printed `blocked` Decision whose reason is in the closed
    enumeration (INV-9: a refusal names a state with an exit; a bare rc 1, a
    signal or a `render` Decision with rc != 0 is not one). It never answers
    rc 0 `render` while the copy the ledger points at is gone. Each call only
    appends to the ledger as the previous call left it, and never past a
    forward edge.
    """
    import start_helpers as sh

    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    token = {"AF_ATTEMPT_TOKEN": sh.attempt_token(rp, run)}
    emitted = [r["payload"] for r in sh.of_type(rp, run, "render.emitted")][-1]
    render_copy = rp.common / "agent-flow" / emitted["render_ref"]["path"]
    assert render_copy.is_file() and hashlib.sha256(render_copy.read_bytes()).hexdigest() == emitted["render_digest"]
    # the fixture's own control: with the copy in place `continue` prints the render and its digest
    control = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=token))
    assert control["decision"] == {"decision": "render"}
    assert Path(control["render"]["path"]).read_bytes() == render_copy.read_bytes()
    assert control["render"]["sha256"] == emitted["render_digest"]

    constants = json.loads(_af(af_bin, tmp_path, "boundary", "--dump-constants", env=_env(tmp_path)).stdout)
    render_copy.unlink()
    ledger = sh.ledger_path(rp, run)
    before = ledger.read_bytes()
    for call, env in enumerate(({}, token, {}, token), 1):
        result = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=env)
        out = f"call {call} ({'token' if env else 'no token'}): rc={result.returncode} stdout={result.stdout!r} stderr={result.stderr!r}"
        shown = sh.report(result) if result.stdout.strip() else {}
        decision = shown.get("decision", {})
        if result.returncode == 0 and decision.get("decision") == "render":
            assert render_copy.is_file(), f"`continue` answers rc 0 `render` while the recorded copy {render_copy} is gone; {out}"
            assert hashlib.sha256(render_copy.read_bytes()).hexdigest() == emitted["render_digest"], out
            if env:
                assert "render" in shown, out
                assert Path(shown["render"]["path"]).is_file(), f"`render.path` points at nothing; {out}"
                assert hashlib.sha256(Path(shown["render"]["path"]).read_bytes()).hexdigest() == shown["render"]["sha256"] == emitted["render_digest"], out
        else:
            assert result.returncode > 0, out
            assert decision.get("decision") == "blocked", f"a refusal without a `blocked` Decision; {out}"
            assert decision.get("reason") in constants["blocked_reasons"], out
        after = ledger.read_bytes()
        assert after.startswith(before), f"the ledger is append-only; {out}"
        assert not {"edge.taken", "run.done"} & {r["type"] for r in lf.read_records(ledger)[len(before.splitlines()):]}, out
        before = after


def _work_render(af_bin: Path, tmp_path: Path):
    """A real run rendered at its work node: `(rp, run, ws, token env, emitted payload, copy path)`."""
    import start_helpers as sh

    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    token = {"AF_ATTEMPT_TOKEN": sh.attempt_token(rp, run)}
    emitted = [r["payload"] for r in sh.of_type(rp, run, "render.emitted")][-1]
    copy_path = rp.common / "agent-flow" / emitted["render_ref"]["path"]
    assert hashlib.sha256(copy_path.read_bytes()).hexdigest() == emitted["render_digest"]
    return rp, run, ws, token, emitted, copy_path


def test_a_render_copy_with_other_bytes_is_rewritten_to_the_recorded_digest_without_a_record(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `render.emitted{render_ref{path, sha256}}`(파생 파일은 원장의 digest로 고정)·§8.3(render 입력은 ledger + pin된 bundle뿐): run 디렉터리의 render 사본이 기록과 다른 바이트로 바뀌어 있으면 `continue`는 같은 입력으로 render를 다시 계산해 digest가 `render_digest`와 같을 때 사본을 기록된 바이트로 되돌리고 rc 0 `render`로 답한다 — 다른 바이트를 가리키는 `render`를 내지 않으며 원장에는 아무것도 덧붙이지 않는다.

    A real run is rendered at its work node. The copy is overwritten with other
    bytes. `continue` (without and with the attempt token, twice each) answers
    rc 0 `render`; afterwards the copy holds the bytes of the recorded
    `render_digest` (the token calls print that path and digest), and the
    ledger bytes are exactly as they were before the call: no append at all.
    """
    import start_helpers as sh

    rp, run, ws, token, emitted, render_copy = _work_render(af_bin, tmp_path)
    ledger = sh.ledger_path(rp, run)
    control = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=token))
    assert control["decision"] == {"decision": "render"}
    for other in (b"", b"not the render\n", render_copy.read_bytes() + b"tail\n"):
        for call, env in enumerate(({}, token, {}, token), 1):
            render_copy.write_bytes(other)
            before = ledger.read_bytes()
            result = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=env)
            out = f"other={other[:12]!r} call {call}: rc={result.returncode} stdout={result.stdout!r} stderr={result.stderr!r}"
            assert result.returncode == 0, out
            shown = sh.report(result)
            assert shown["decision"] == {"decision": "render"}, out
            assert hashlib.sha256(render_copy.read_bytes()).hexdigest() == emitted["render_digest"], out
            if env:
                assert Path(shown["render"]["path"]).read_bytes() == render_copy.read_bytes(), out
                assert shown["render"]["sha256"] == emitted["render_digest"], out
            assert ledger.read_bytes() == before, f"`continue` appended while only rewriting a copy; {out}"


def test_a_render_copy_that_is_a_symlink_or_a_fifo_is_replaced_by_the_recorded_bytes(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-9·§5 `render.emitted{render_ref}`: render 사본 자리가 읽을 수 없는 항목(다른 바이트를 가진 파일로 가는 symlink, FIFO)이면 `continue`가 `io`를 되풀이해 사람이 runtime root를 고쳐야만 빠지는 상태가 되면 안 된다 — 같은 입력으로 다시 계산한 digest가 `render_digest`와 같으면 그 이름을 따라가지 않고 정규 파일로 교체해 rc 0 `render`로 답한다.

    A real run is rendered at its work node. The copy is replaced by (a) a
    symlink to a file holding other bytes and (b) a FIFO. `continue` (without
    and with the attempt token) answers rc 0 `render`; the copy is then a
    regular file (not a link) holding the recorded `render_digest`, the symlink
    target keeps its bytes (never followed or written through), and the ledger
    bytes are unchanged (no record).
    """
    import start_helpers as sh

    rp, run, ws, token, emitted, render_copy = _work_render(af_bin, tmp_path)
    ledger = sh.ledger_path(rp, run)
    outside = tmp_path / "outside-target"
    for kind in ("symlink", "fifo"):
        for env in ({}, token):
            render_copy.unlink(missing_ok=True)
            if kind == "symlink":
                outside.write_bytes(b"other bytes\n")
                render_copy.symlink_to(outside)
            else:
                os.mkfifo(render_copy)
            before = ledger.read_bytes()
            result = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=env)
            out = f"{kind} {'token' if env else 'no token'}: rc={result.returncode} stdout={result.stdout!r} stderr={result.stderr!r}"
            assert result.returncode == 0, out
            shown = sh.report(result)
            assert shown["decision"] == {"decision": "render"}, out
            assert render_copy.is_file() and not render_copy.is_symlink(), out
            assert hashlib.sha256(render_copy.read_bytes()).hexdigest() == emitted["render_digest"], out
            if kind == "symlink":
                assert outside.read_bytes() == b"other bytes\n", f"the symlink target was written through; {out}"
            if env:
                assert shown["render"]["sha256"] == emitted["render_digest"], out
            assert ledger.read_bytes() == before, out


def test_a_render_that_cannot_be_recomputed_to_its_recorded_digest_is_blocked_and_never_written(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §4.3 INV-9·§14.1·§8.3: 사본이 없고(또는 다르고) 같은 입력으로 다시 계산한 render의 digest가 기록 `render_digest`와 다르면(render가 읽는 plan 사본 `runs/<run>/plan/<rev>.json`이 바뀜) `continue`는 rc > 0과 닫힌 열거 안의 사유를 가진 `blocked` Decision으로 답하고, 틀린 바이트를 사본으로 쓰지 않으며 원장에는 `edge.taken`·`run.done`을 덧붙이지 않는다; 입력을 되돌리면 같은 run이 `continue`로 전진해 사본이 기록된 바이트로 다시 생긴다.

    The work-node render reads the validated plan copy, which no bundle
    observation re-checks. The plan copy is changed and the render copy is
    deleted (then overwritten with other bytes). `continue`, with and without
    the token, refuses with a printed `blocked` Decision (rc > 0, reason in
    `boundary --dump-constants`), writes nothing to the copy, carries no
    `render` and only appends to the ledger. Restoring the plan copy lets the
    next `continue` answer `render` and the copy holds the recorded digest.
    """
    import start_helpers as sh

    rp, run, ws, token, emitted, render_copy = _work_render(af_bin, tmp_path)
    constants = json.loads(_af(af_bin, tmp_path, "boundary", "--dump-constants", env=_env(tmp_path)).stdout)
    plan_copies = sorted((rp.common / "agent-flow" / "runs" / run / "plan").glob("*.json"))
    assert plan_copies, "the fixture has a validated plan copy"
    plan = plan_copies[-1]
    plan_bytes = plan.read_bytes()
    ledger = sh.ledger_path(rp, run)
    for tamper in (None, b"not the render\n"):
        plan.write_bytes(plan_bytes + b" ")
        if tamper is None:
            render_copy.unlink()
        else:
            render_copy.write_bytes(tamper)
        before = ledger.read_bytes()
        for call, env in enumerate(({}, token, {}, token), 1):
            result = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=env)
            out = f"tamper={tamper!r} call {call}: rc={result.returncode} stdout={result.stdout!r} stderr={result.stderr!r}"
            assert result.returncode > 0, out
            shown = sh.report(result)
            decision = shown["decision"]
            assert decision["decision"] == "blocked" and decision["reason"] in constants["blocked_reasons"], out
            assert "render" not in shown, out
            if tamper is None:
                assert not render_copy.exists(), f"a copy was written although the render cannot be reproduced; {out}"
            else:
                assert render_copy.read_bytes() == tamper, out
            after = ledger.read_bytes()
            assert after.startswith(before), out
            assert not {"edge.taken", "run.done"} & {r["type"] for r in lf.read_records(ledger)[len(before.splitlines()):]}, out
            before = after
    plan.write_bytes(plan_bytes)
    healed = sh.af(rp, "continue", "--run", run, cwd=ws, extra_env=token)
    assert healed.returncode == 0, healed.stderr
    assert sh.report(healed)["decision"] == {"decision": "render"}
    assert hashlib.sha256(render_copy.read_bytes()).hexdigest() == emitted["render_digest"]


def test_known_mismatch_an_unrecomputable_render_copy_blocks_continue_while_status_still_shows_render(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 "render 입력" 불릿의 알려진 한계 — 알려진 불일치(현재 동작의 특성화 테스트, 바람직한 상태를 주장하지 않는다): render가 읽는 plan 사본이 바뀌고 render 사본이 없어 기록 digest까지 다시 계산할 수 없으면 `continue`는 rc > 0 `blocked(bundle_invalid)`로 답하지만, `status`·`replay`는 ledger만으로 Decision을 계산하므로 같은 run을 여전히 `render`로 보인다(`recovery`는 null). 둘을 맞추는 변경이 들어오면 이 테스트가 먼저 RED가 되어 설계 문장과 함께 고치게 한다.

    The plan copy is changed and the render copy deleted. `continue` is
    `blocked(bundle_invalid)` with rc 2 and appends nothing; the `af status`
    row of the run has `decision == render`, `recovery == null` and
    `af replay` ends in `final == render` (rc 0).
    """
    import start_helpers as sh

    rp, run, ws, token, emitted, render_copy = _work_render(af_bin, tmp_path)
    plan = sorted((rp.common / "agent-flow" / "runs" / run / "plan").glob("*.json"))[-1]
    plan.write_bytes(plan.read_bytes() + b" ")
    render_copy.unlink()
    ledger = sh.ledger_path(rp, run)
    before = ledger.read_bytes()
    blocked = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert blocked.returncode == 2, blocked.stderr
    assert sh.report(blocked)["decision"] == _blocked("bundle_invalid")
    assert ledger.read_bytes() == before and not render_copy.exists()
    row = {r["run"]: r for r in sh.report(sh.af(rp, "status", cwd=rp.leader))["runs"]}[run]
    assert row["decision"] == {"decision": "render"} and row["recovery"] is None, row
    replayed = sh.af(rp, "replay", "--run", run)
    assert replayed.returncode == 0, replayed.stderr
    assert json.loads(replayed.stdout)["final"] == {"decision": "render"}
