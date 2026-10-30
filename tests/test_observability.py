"""Observability guards (design §32.x `feat/1b-observability`: G-P19 `status --watch` and the
`af-events/1` OTel correlation stream, G-P20 `managed_hooks_present`, G-P21 `policy.subagents`).

Output contract read here:

* ``af status --watch`` prints JSON Lines: projection mode
  ``{"watch": "status", run, seq, hash, ended, status, waiting_on, last_progress_at}``
  — the first line at once, later lines only when the projection changes; it
  ends rc 0 when the run ends, rc 1 at ``--max-events`` / ``--timeout``, rc 2
  on a damaged ledger, and never writes anything;
* ``--events`` prints one ``af-events/1`` line per ledger record:
  ``{schema, trace_id, span_id, parent_span_id, name, time, attributes}`` with
  ``trace_id`` = the run id without dashes and span ids
  ``sha256("af-span/1\\0" + run + "\\0" + key)[:16]`` (keys ``run``,
  ``invocation:<id>``, ``attempt:<task>:<n>``, ``command:<seq>``);
* ``evidence.review.provenance.managed_hooks_present`` is the controller's
  observation of the Claude managed settings file (``AF_TEST_CLAUDE_MANAGED_SETTINGS``
  names it in tests), ``null`` for providers without a declared location;
* ``policy.pinned.subagents ∈ {on, read_only, off}`` (kit default
  ``read_only``) shapes rule 3 of the render and marks the host session
  ``run.created.host_compat.degraded_delta.subagents_policy: advisory``.

Nothing here imports the implementation.
"""

from __future__ import annotations

import hashlib
import json
import os
import queue
import subprocess
import threading
import time
from pathlib import Path

import pytest

import boundary_helpers as bh
import graph_helpers as gh
import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh

ROOT = Path(__file__).resolve().parent.parent
READ_ONLY_CLAUSE = "; splitting write work across subagents."
OFF_CLAUSE = "; starting subagents (`policy.subagents: off`)."


# --- helpers -------------------------------------------------------------------------


class Watch:
    """A running `af status --watch` whose stdout lines arrive on a queue."""

    def __init__(self, repo: bh.Repo, *args: str, extra_env: dict | None = None):
        self.proc = subprocess.Popen(
            [str(repo.binary), "status", "--watch", *args], cwd=repo.leader,
            env=ih.env(repo.home, extra_env), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.lines: queue.Queue[str] = queue.Queue()
        self._reader = threading.Thread(target=self._read, daemon=True)
        self._reader.start()

    def _read(self) -> None:
        assert self.proc.stdout is not None
        for line in self.proc.stdout:
            self.lines.put(line)

    def next(self, timeout: float = 15.0) -> dict:
        return json.loads(self.lines.get(timeout=timeout))

    def none_within(self, seconds: float) -> bool:
        try:
            line = self.lines.get(timeout=seconds)
        except queue.Empty:
            return True
        raise AssertionError(f"unexpected watch line: {line}")

    def wait(self, timeout: float = 15.0) -> tuple[int, str]:
        rc = self.proc.wait(timeout=timeout)
        self._reader.join(timeout=5)
        assert self.proc.stderr is not None
        return rc, self.proc.stderr.read()

    def kill(self) -> None:
        if self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait()


def _replace_ledger(repo: bh.Repo, run: bh.Run, *records: dict) -> None:
    """Append fixture records the way `af` does: a whole new file renamed over the ledger."""
    run.records = [*run.records, *records]
    ledger = lf.run_dir(repo.common, run.run) / "ledger.jsonl"
    tmp = ledger.with_name(".fixture-ledger.tmp")
    tmp.write_bytes(lf.ledger_bytes(lf.seal(run.run, run.records)))
    os.chmod(tmp, 0o600)
    os.replace(tmp, ledger)


def _aborted() -> dict:
    return lf.rec("run.aborted", {"authorized_by": lf.AUTHORIZED, "recorded_by": lf.RECORDED})


def _status_json(repo: bh.Repo, run: str) -> dict:
    result = sh.af(repo, "status", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr
    found = sh.status_json(result)
    assert found is not None, result.stdout
    return found


def _span(run: str, key: str) -> str:
    return hashlib.sha256(b"af-span/1\0" + run.encode() + b"\0" + key.encode()).hexdigest()[:16]


def _expected_events(run: str, records: list[dict]) -> list[dict]:
    """The design §32.x attribution rule, written independently of `af`."""
    out = []
    current = None
    node_of: dict[str, str] = {}
    for r in records:
        p, kind = r["payload"], r["type"]
        if kind == "node.entered":
            current = p["invocation"]
            node_of[current] = p["path"]
        inv = p["from_invocation"] if kind == "edge.taken" else current
        inv_span = _span(run, f"invocation:{inv}") if inv else None
        run_span = _span(run, "run")
        attempt_span = (_span(run, f"attempt:{r.get('task') or '-'}:{r['attempt']}")
                        if r.get("attempt") is not None else None)
        if kind == "evidence.command":
            span_kind, span, parent = "command", _span(run, f"command:{r['seq']}"), attempt_span or inv_span or run_span
        elif attempt_span is not None:
            span_kind, span, parent = "attempt", attempt_span, inv_span or run_span
        elif inv is not None:
            span_kind, span, parent = "invocation", inv_span, run_span
        else:
            span_kind, span, parent = "run", run_span, None
        attrs = {"agent_flow.run_id": run, "agent_flow.seq": r["seq"], "agent_flow.record.hash": r["hash"],
                 "agent_flow.span.kind": span_kind, "agent_flow.actor.kind": r["actor"]["kind"]}
        if inv is not None:
            attrs["agent_flow.invocation"] = inv
            if inv in node_of:
                attrs["agent_flow.node"] = node_of[inv]
        if r.get("task") is not None:
            attrs["agent_flow.task"] = r["task"]
        if r.get("attempt") is not None:
            attrs["agent_flow.attempt"] = r["attempt"]
        if r["actor"].get("host") is not None:
            attrs["agent_flow.host"] = r["actor"]["host"]
        if r["actor"].get("session_id") is not None:
            attrs["session.id"] = r["actor"]["session_id"]
        if kind in ("cost.call", "provider.error"):
            attrs["agent_flow.call_id"] = p["call_id"]
        if kind == "edge.taken":
            attrs["agent_flow.edge.key"] = p["key"]
            attrs["agent_flow.edge.class"] = p["class"]
            attrs["agent_flow.edge.to_invocation"] = p["to_invocation"]
        out.append({"schema": "af-events/1", "trace_id": run.replace("-", ""), "span_id": span,
                    "parent_span_id": parent, "name": kind, "time": r["ts"], "attributes": attrs})
        if kind == "edge.taken":
            current = p["to_invocation"]
            node_of.setdefault(current, p["to_path"])
    return out


# --- G-P19 status --watch -------------------------------------------------------------


def test_status_watch_follows_changes_without_writing_and_ends_with_the_run(af_bin: Path, tmp_path: Path):
    """원장 #181·#295 — 유지(status는 표시만 — 쓰기 0, 판정 불변) — 설계 §32.x feat/1b-observability 1·§6 `status`: `af status --watch`는 첫 줄을 바로 내고 projection이 바뀔 때만 다음 줄을 낸다(projection 불변 append는 줄 0); 그 줄의 `status`는 `af status`의 `status_json`(token 없이)과 같다; watch 동안 run 디렉터리·leader·common dir 어디에도 쓰지 않고 lock 파일도 만들지 않는다; 다른 프로세스의 `abort`가 run을 끝내면 마지막 줄(`ended: true`) 뒤 rc 0."""
    repo = bh.setup_repo(af_bin, tmp_path)
    run = bh.make_run(repo, 1)
    directory = lf.run_dir(repo.common, run.run)
    before_leader = bh.leader_state(repo)
    watch = Watch(repo, "--run", run.run, "--timeout", "60")
    try:
        first = watch.next()
        records = lf.read_records(directory / "ledger.jsonl")
        assert first["watch"] == "status" and first["run"] == run.run
        assert first["seq"] == records[-1]["seq"] and first["hash"] == records[-1]["hash"]
        assert first["ended"] is False
        expected = _status_json(repo, run.run)
        assert first["status"] == {**expected, "approval_command": None}
        assert set(first) == {"watch", "run", "seq", "hash", "ended", "status", "waiting_on", "last_progress_at"}
        # A projection-neutral append (a cost record) makes no line.
        names_before = sorted(p.name for p in directory.iterdir())
        _replace_ledger(repo, run, lf.cost_call("call-1"))
        assert watch.none_within(2.5)
        assert sorted(p.name for p in directory.iterdir()) == names_before
        assert not (directory / "ledger.lock").exists()
        assert bh.leader_state(repo) == before_leader
        # Another process ends the run.
        aborted = sh.af(repo, "abort", "--run", run.run)
        assert aborted.returncode == 0, aborted.stdout + aborted.stderr
        last = watch.next()
        assert last["ended"] is True and last["seq"] > first["seq"]
        assert last["status"] != first["status"]
        rc, err = watch.wait()
        assert rc == 0, err
        assert watch.lines.empty()
    finally:
        watch.kill()


def test_status_watch_is_bounded_and_refuses_bad_options(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x feat/1b-observability 1: watch 출력은 유계다 — `--max-events 1`은 한 줄 뒤 rc 1 + stderr `max events reached at seq <n>`, `--timeout 1`은 약 1초 뒤 rc 1 + stderr `timeout`; 이미 끝난 run은 줄 하나 뒤 rc 0; 옵션 오류(`--watch` 없는 `--events`·`--timeout`, `--events` 없는 `--after-seq`, 범위 밖 값, 중복)는 usage rc 2이고 따라갈 run이 없으면 rc 2 stdout 0."""
    repo = bh.setup_repo(af_bin, tmp_path)
    nothing = sh.af(repo, "status", "--watch")
    assert nothing.returncode == 2 and nothing.stdout == ""
    assert "no run to follow" in nothing.stderr
    run = bh.make_run(repo, 2)
    capped = sh.af(repo, "status", "--watch", "--run", run.run, "--max-events", "1")
    assert capped.returncode == 1, capped.stdout + capped.stderr
    assert len(capped.stdout.splitlines()) == 1
    assert f"max events reached at seq {len(run.records)}" in capped.stderr
    began = time.monotonic()
    timed = sh.af(repo, "status", "--watch", "--run", run.run, "--timeout", "1")
    assert timed.returncode == 1 and "timeout" in timed.stderr
    assert 0.9 <= time.monotonic() - began < 10
    assert len(timed.stdout.splitlines()) == 1
    events = sh.af(repo, "status", "--watch", "--events", "--run", run.run, "--max-events", "3")
    assert events.returncode == 1 and len(events.stdout.splitlines()) == 3
    assert "resume with --after-seq 3" in events.stderr
    for bad in (["status", "--events"], ["status", "--timeout", "5"], ["status", "--max-events", "5"],
                ["status", "--watch", "--after-seq", "1"], ["status", "--watch", "--timeout", "0"],
                ["status", "--watch", "--timeout", "86401"], ["status", "--watch", "--max-events", "0"],
                ["status", "--watch", "--max-events", "100001"], ["status", "--watch", "--watch"],
                ["status", "--watch", "--events", "--after-seq", "-1"], ["status", "--watch", "--timeout", "x"]):
        result = sh.af(repo, *bad, "--run", run.run)
        assert result.returncode == 2, (bad, result.stdout, result.stderr)
        assert result.stdout == "", bad
    _replace_ledger(repo, run, _aborted())
    ended = sh.af(repo, "status", "--watch", "--run", run.run)
    assert ended.returncode == 0, ended.stderr
    [line] = [json.loads(x) for x in ended.stdout.splitlines()]
    assert line["ended"] is True


def test_status_watch_events_carry_otel_ids_and_no_payload(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §12·§32.x feat/1b-observability 2(G-P19 OTel 상관): `--events`는 레코드마다 `af-events/1` 한 줄 — `trace_id` = run id 32 hex, span = run/invocation/attempt/command(`edge.taken`이 invocation 경계), 부모 규칙·닫힌 attribute 집합(`session.id` = `actor.session_id`); payload의 자유 문자열·argv는 한 바이트도 없다; 같은 ledger → 같은 바이트, `--after-seq n`은 전체 출력의 n줄 뒤와 같다."""
    repo = bh.setup_repo(af_bin, tmp_path)
    marker_item = {"spec_id": "S1", "requirement": "FREE-TEXT-MARKER requirement",
                   "verifier": {"kind": "manual", "target": None}}
    run = bh.make_run(repo, 3)
    run.records = [r if r["type"] != "spec.baselined" else lf.spec_baselined([marker_item]) for r in run.records]
    _replace_ledger(repo, run, lf.evidence_command(["echo", "ARGV-MARKER"], 0), lf.cost_call("call-7"),
                    lf.edge_taken("i3", "exited", "verify", "i4"), _aborted())
    full = sh.af(repo, "status", "--watch", "--events", "--run", run.run)
    assert full.returncode == 0, full.stderr
    assert "FREE-TEXT-MARKER" not in full.stdout and "ARGV-MARKER" not in full.stdout
    lines = full.stdout.splitlines()
    got = [json.loads(x) for x in lines]
    records = lf.read_records(lf.run_dir(repo.common, run.run) / "ledger.jsonl")
    assert got == _expected_events(run.run, records)
    for line in lines:  # canonical: sorted keys, compact
        assert line == json.dumps(json.loads(line), sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    kinds = {e["attributes"]["agent_flow.span.kind"] for e in got}
    assert kinds == {"run", "invocation", "attempt", "command"}
    assert any(e["attributes"].get("session.id") == "sess-1" for e in got)
    again = sh.af(repo, "status", "--watch", "--events", "--run", run.run)
    assert again.stdout == full.stdout
    tail = sh.af(repo, "status", "--watch", "--events", "--after-seq", "5", "--run", run.run)
    assert tail.returncode == 0 and tail.stdout.splitlines() == lines[5:]


def test_status_watch_reports_a_damaged_ledger_with_rc_2(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x feat/1b-observability 1(d)·AGENTS "손상을 빈 상태로 읽지 않는다": 처음부터 손상된 ledger는 rc 2(stdout 0), watch 도중 손상되면 그때까지의 줄 뒤 rc 2 — 어느 쪽도 빈 run이나 끝난 run으로 읽지 않는다."""
    repo = bh.setup_repo(af_bin, tmp_path)
    run = bh.make_run(repo, 4)
    ledger = lf.run_dir(repo.common, run.run) / "ledger.jsonl"
    watch = Watch(repo, "--run", run.run, "--timeout", "60")
    try:
        assert watch.next()["ended"] is False
        tmp = ledger.with_name(".fixture-ledger.tmp")
        tmp.write_bytes(ledger.read_bytes() + b"{not json\n")
        os.replace(tmp, ledger)
        rc, err = watch.wait()
        assert rc == 2 and "af status" in err, err
    finally:
        watch.kill()
    broken = sh.af(repo, "status", "--watch", "--run", run.run)
    assert broken.returncode == 2 and broken.stdout == ""


# --- G-P20 managed_hooks_present ------------------------------------------------------


def _managed(tmp_path: Path, name: str, body) -> Path:
    path = tmp_path / name
    if body == "fifo":
        os.mkfifo(path)
    elif body == "dir":
        path.mkdir()
    elif body is not None:
        path.write_text(body if isinstance(body, str) else json.dumps(body), encoding="utf-8")
    return path


_HOOK = {"PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": "true"}]}]}


@pytest.mark.parametrize("case,body,want", [
    ("hooks", {"hooks": _HOOK}, True),
    # §32.x feat/1b-freeze-defaults O2: only a positive observation is a bool.
    ("absent", None, None),
    ("no-hooks", {"permissions": {}, "hooks": {"Stop": []}}, None),
    ("disabled", {"disableAllHooks": True, "hooks": _HOOK}, None),
    ("fifo", "fifo", None),
])
def test_reviewer_provenance_records_managed_hooks_observed_before_spawn(af_bin: Path, tmp_path: Path,
                                                                         case, body, want):
    """원장 #295 — 유지(host 설정은 읽기 전용, 일반 파일만 — 연 파일을 type 검사) — 설계 §32.x feat/1b-observability 3(G-P20): 제어기가 reviewer spawn 직전 Claude managed settings를 관측해 `provenance.managed_hooks_present`에 기록한다 — hook 선언 → true, 그 밖(파일 부재·hook 없음·`disableAllHooks`·FIFO(정규 파일 아님 — 막히지 않는다)) → null(§32.x `feat/1b-freeze-defaults` O2 — 양성 관측만 bool); Codex는 선언된 위치가 없어 null; 어느 값이든 승인 판정을 바꾸지 않는다."""
    rp, body_, _ = rh.setup(af_bin, tmp_path)
    path = _managed(tmp_path, "managed-settings.json", body)
    env = {**rh.config(tmp_path, {}), "AF_TEST_CLAUDE_MANAGED_SETTINGS": str(path)}
    _, result = rh.to_review(rp, body_, env)
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    got = {r["payload"]["reviewer"]: r["payload"]["provenance"]["managed_hooks_present"] for r in rh.reviews(rp, body_)}
    assert got == {"claude": want, "codex": None}


# --- G-P21 policy.subagents -----------------------------------------------------------


def _render_with(af_bin: Path, repo: Path, n: int, **policy) -> str:
    run = gh.Run(af_bin, repo, n, [lf.run_created(), lf.policy_pinned(**policy), lf.bundle_pinned(),
                                   lf.node_entered("i1", "spec", "spec"), lf.spec_baselined(),
                                   lf.attempt_reserved("t1", 1)])
    assert run.decision() == {"decision": "render"}
    result = run.render(run.token())
    assert result.returncode == 0, result.stderr
    return result.stdout


def test_policy_subagents_shapes_rule_3_of_the_render(af_bin: Path, tmp_path: Path):
    """원장 #244 — 유지(subagent read-only 지시는 권한이 아니다 — 표면화만) — 설계 §32.x feat/1b-observability 4(G-P21): render rule 3의 마지막 절만 pin된 `policy.subagents`를 따른다 — 키 없음 = `read_only`(1a 바이트 그대로), `off` = "starting subagents", `on` = 절 없음; 그 밖의 바이트는 같다."""
    repo = gh.repo(af_bin, tmp_path)
    absent = _render_with(af_bin, repo, 21)
    read_only = _render_with(af_bin, repo, 22, subagents="read_only")
    off = _render_with(af_bin, repo, 23, subagents="off")
    on = _render_with(af_bin, repo, 24, subagents="on")
    norm = {n: text.replace(lf.run_id(n), "<run>") for n, text in ((21, absent), (22, read_only), (23, off), (24, on))}
    assert READ_ONLY_CLAUSE in absent
    assert norm[22] == norm[21]
    assert norm[23] == norm[21].replace(READ_ONLY_CLAUSE, OFF_CLAUSE, 1)
    assert norm[24] == norm[21].replace(READ_ONLY_CLAUSE, ".", 1)
    bad = gh.Run(af_bin, repo, 25, [lf.run_created(), lf.policy_pinned(subagents="maybe"), lf.bundle_pinned()])
    assert bad.decision() != {"decision": "render"}


def test_policy_subagents_is_pinned_and_marks_the_host_session_advisory(af_bin: Path, tmp_path: Path):
    """원장 #244 — 유지 — 설계 §32.x feat/1b-observability 4·§31 G-P21: `start`가 `policy.subagents`(기본 `read_only`, team `policy_envelope`로 선언)를 `policy.pinned`에 1회 pin한다; `read_only`·`off`는 host 세션이라 `host_compat.degraded_delta.subagents_policy: advisory`, `on`은 delta 없음; status 행 `subagents{policy, enforcement}`; 잘못된 값은 `start` rc 2; `af policy override subagents`는 거부(레코드 0)."""
    spec = "- S1: works (verify: manual)\n"
    cases = {None: ("read_only", {"subagents_policy": "advisory"}), "off": ("off", {"subagents_policy": "advisory"}),
             "on": ("on", None)}
    for value, (pinned, delta) in cases.items():
        rp = sh.setup(af_bin, tmp_path / f"case-{value}")
        if value is not None:
            sh.team(rp, f"schema: 1\npolicy_envelope:\n  subagents: {value}\n")
        body, _ = sh.ok_start(rp, "--spec", str(sh.write(rp.tmp / "spec-in.md", spec)))
        run = body["run"]
        assert sh.one(rp, run, "policy.pinned")["subagents"] == pinned
        assert sh.one(rp, run, "run.created")["host_compat"].get("degraded_delta") == delta
        row = [r for r in sh.report(sh.af(rp, "status", "--run", run))["runs"] if r["run"] == run][0]
        assert row["subagents"] == {"policy": pinned, "enforcement": "advisory" if delta else None}
        if value is None:
            ledger = sh.ledger_path(rp, run).read_bytes()
            ws = body["ws"]["name"]
            refused = sh.af(rp, "policy", "override", "subagents", "on", "--worktree", ws,
                            cwd=Path(body["ws"]["path"]))
            assert refused.returncode == 2, refused.stdout + refused.stderr
            assert sh.ledger_path(rp, run).read_bytes() == ledger
    bad = sh.setup(af_bin, tmp_path / "case-bad")
    sh.team(bad, "schema: 1\npolicy_envelope:\n  subagents: maybe\n")
    result = sh.start(bad, "--spec", str(sh.write(bad.tmp / "spec-in.md", spec)))
    assert result.returncode == 2, result.stdout + result.stderr
