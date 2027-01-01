"""The work-type router, first unit: the agent picks the composition before ``start`` and the controller records
the choice as advice only (proposal ``docs/design/proposals/work-type-router.md`` §3.1·§3.3·§3.4·§4·§5,
guards 1–7 of §7; the §9 choices as decided for this unit: option A, V19 (a), the team pin wins, no early stop,
the four kit graphs as candidates).

    af composition list --routing                                     # the kit routing table (read only)
    af start --composition <id>@<v> --route <route.json>              # run.created, then route.recorded

``route.json`` is ``{schema: 1, choice, considered[], reason, supersedes}``. ``start`` checks it before anything
exists (closed shape, the routing table, ``choice`` = the composition, the team pin, ``supersedes`` names an
aborted run, the common secret check on ``reason``) and appends ``route.recorded`` right after ``run.created``;
``bundle.pinned.graph.selected_by`` is ``agent``. No handler reads the record: the Decision columns of runs that
differ only in it are byte-identical (guard 4). Whether the choice was right shows in the chosen graph's own gates.

Read here: ``start``'s report and refusal, the ledger, what a refused start leaves on disk, ``status``, ``export``,
``replay`` and ``decl check composition``. Nothing here imports the implementation, and no model is called.
"""

from __future__ import annotations

import copy
import hashlib
import io
import json
import re
import subprocess
import tarfile
from pathlib import Path

import yaml

import decl_helpers as dh
import graph_helpers as gh
import ledger_fixture as lf
import start_helpers as sh

REPO = Path(__file__).resolve().parent.parent
ROUTING = REPO / "assets" / "compositions" / "routing.yaml"
CORE = REPO / "assets" / "compositions" / "core-stage1" / "1.yaml"
TABLE = ("core-stage1@1", "bugfix@1", "refactor@1", "figure-out@1")
CODE_GRAPHS = ("core-stage1@1", "bugfix@1", "refactor@1")

PY = {"pyproject.toml": "[project]\nname = \"x\"\n", "src/lib.py": "ANSWER = 42\n"}
SECRET = "ghp_" + "a1B2c3D4e5" * 4
REASON = "a reproducible defect: the flag is ignored; a failing test can be written first"


# --- helpers ---------------------------------------------------------------------------------------

def _route_doc(**over) -> dict:
    doc = {"schema": 1, "choice": "bugfix@1", "considered": ["core-stage1@1", "bugfix@1"], "reason": REASON,
           "supersedes": None}
    doc.update(over)
    return doc


def _route(rp, name: str = "route.json", raw: str | None = None, **over) -> Path:
    """A route file outside the repository (the agent's statement; never committed)."""
    path = rp.tmp / "routes" / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(raw if raw is not None else json.dumps(_route_doc(**over)), encoding="utf-8")
    return path


def _start(rp, route: Path | None, composition: str | None, *extra: str) -> subprocess.CompletedProcess[str]:
    args = ("--route", str(route)) if route is not None else ()
    return sh.start(rp, *args, *extra, composition=composition)


def _answer(result: subprocess.CompletedProcess[str]) -> dict:
    """What `start` answered: rc, its refusal code and message (stdout JSON line), stderr — also when stdout is
    not a report at all (a usage error writes nothing to stdout)."""
    try:
        body = sh.report(result)
    except (ValueError, IndexError):
        body = {}
    return {"rc": result.returncode, "refused": body.get("refused"), "message": body.get("message", ""),
            "stderr": result.stderr.strip()[:400]}


def _refused(rp, route: Path | None, composition: str | None, code: str, *extra: str) -> dict:
    """A refused `start --route`: rc 2 with ``code``, and nothing left behind (run, claim, ws, branch, bundle)."""
    before = sh.residue(rp)
    got = _answer(_start(rp, route, composition, *extra))
    assert (got["rc"], got["refused"]) == (2, code), got
    assert sh.residue(rp) == before
    return got


def _files_under(*roots: Path) -> list[Path]:
    return [p for root in roots if root.exists() for p in root.rglob("*") if p.is_file()]


# --- guard 1: the choice is the composition ---------------------------------------------------------

def test_a_route_whose_choice_is_not_the_composition_is_refused_and_leaves_nothing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 1·M2·§3.1: `--route`의 `choice`가 `--composition`과 다르면
    rc 2 `route_choice_mismatch`이고 run·claim·ws·branch·bundle 잔류 0이다(`--composition` 없이 `--route`만 줘도 같다 —
    choice를 composition으로 대신 쓰지 않는다). 대조군: 같은 route를 `--composition bugfix@1`로 주면 시작되고
    `route.recorded`는 `run.created` 바로 다음 한 건이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    route = _route(rp, choice="bugfix@1")
    got = _refused(rp, route, "core-stage1@1", "route_choice_mismatch")
    assert "bugfix@1" in got["message"] and "core-stage1@1" in got["message"], got
    _refused(rp, route, None, "route_choice_mismatch")
    assert not (rp.common / "agent-flow" / "runs").exists() or not any((rp.common / "agent-flow" / "runs").iterdir())

    body, _ = sh.ok_start(rp, "--route", str(route), composition="bugfix@1")
    records = sh.records(rp, body["run"])
    assert [r["type"] for r in records[:3]] == ["run.created", "route.recorded", "policy.pinned"]
    assert [r["type"] for r in records].count("route.recorded") == 1
    assert records[1]["payload"] == _route_doc(choice="bugfix@1"), records[1]
    graph = sh.one(rp, body["run"], "bundle.pinned")["graph"]
    assert (graph["id"], graph["version"], graph["selected_by"]) == ("bugfix", 1, "agent")


def test_a_route_file_is_a_closed_shape(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §3.4: route 파일은 닫힌 모양이다 — JSON 아님·모르는 키·빠진 키·`schema ≠ 1`·
    512 B 넘는 `reason`·5개 이상이거나 중복된 `considered`·UUIDv7 아닌 `supersedes`·읽을 수 없는 파일은 모두 rc 2
    `route_invalid`이고 잔류 0이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    doc = _route_doc()
    missing = {k: v for k, v in doc.items() if k != "considered"}
    cases = {
        "not-json": "choice: bugfix@1\n",
        "unknown-key": json.dumps({**doc, "confidence": 0.9}),
        "missing-key": json.dumps(missing),
        "schema-2": json.dumps({**doc, "schema": 2}),
        "long-reason": json.dumps({**doc, "reason": "x" * 513}),
        "five-considered": json.dumps({**doc, "considered": [*TABLE, "core-stage1@1"]}),
        "duplicate-considered": json.dumps({**doc, "considered": ["bugfix@1", "bugfix@1"]}),
        "supersedes-shape": json.dumps({**doc, "supersedes": "run-1"}),
        "choice-type": json.dumps({**doc, "choice": 1}),
    }
    for name, raw in cases.items():
        got = _refused(rp, _route(rp, f"{name}.json", raw=raw), "bugfix@1", "route_invalid")
        assert got["message"], (name, got)
    _refused(rp, rp.tmp / "routes" / "absent.json", "bugfix@1", "route_invalid")
    # The 512-byte bound is inclusive.
    body, _ = sh.ok_start(rp, "--route", str(_route(rp, "max.json", reason="y" * 512)), composition="bugfix@1")
    assert sh.one(rp, body["run"], "route.recorded")["reason"] == "y" * 512


# --- guard 2: V19 (a) — only the kit table ----------------------------------------------------------

def test_a_route_choice_outside_the_routing_table_is_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 2·§5 V19 (a): 라우터는 kit 라우팅 표의 id만 고른다 — 저장소 그래프
    (`.agent-flow/compositions/mine/1.yaml`)나 kit에 없는 버전을 `choice`로 주면 rc 2 `route_not_in_table`(그 composition을
    풀기 전에), 표에 없는 id를 `considered`에 넣어도 같다. 잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    mine = CORE.read_text(encoding="utf-8").replace("id: core-stage1", "id: mine")
    sh.write(rp.leader / ".agent-flow" / "compositions" / "mine" / "1.yaml", mine)
    sh.commit_all(rp, "a repository graph")
    got = _refused(rp, _route(rp, "mine.json", choice="mine@1", considered=["mine@1"]), "mine@1",
                   "route_not_in_table")
    assert "mine@1" in got["message"], got
    got = _refused(rp, _route(rp, "v2.json", choice="core-stage1@2", considered=[]), "core-stage1@2",
                   "route_not_in_table")
    assert "core-stage1@2" in got["message"], got
    got = _refused(rp, _route(rp, "considered.json", choice="core-stage1@1", considered=["core-stage1@1", "mine@1"]),
                   "core-stage1@1", "route_not_in_table")
    assert "considered" in got["message"] and "mine@1" in got["message"], got


# --- guard 3: the common secret check on the reason ---------------------------------------------

def test_a_secret_shaped_reason_is_refused_and_never_reaches_disk(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 3·M4·§3.4(AGENTS.md 자유 문자열 규칙): `reason`은 자유 문자열이라
    append 전 공통 비밀 검사(`secret_shaped()`)를 거친다 — 비밀 모양이면 rc 2 `secret_shaped`(메시지는 필드 경로만), run 생성
    0이고 저장소 runtime·state root 어디에도 원문도 마스킹본도 없다. 대조군: 깨끗한 사유는 마스킹 없이 그대로 기록된다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    result = _start(rp, _route(rp, reason=f"the log shows token {SECRET} in the request"), "bugfix@1")
    got = _answer(result)
    assert (got["rc"], got["refused"]) == (2, "secret_shaped"), got
    assert "reason" in got["message"], got
    assert SECRET not in result.stdout + result.stderr
    assert sh.residue(rp) == before and not before["runs"], sh.residue(rp)
    for path in _files_under(rp.common / "agent-flow", sh.state_root(rp), rp.leader / ".agent-flow"):
        data = path.read_bytes()
        assert SECRET.encode() not in data, path
        if path.suffix == ".jsonl":  # no ledger holds a (masked) route record either
            assert b'"route.recorded"' not in data, path

    body, _ = sh.ok_start(rp, "--route", str(_route(rp, "clean.json")), composition="bugfix@1")
    assert sh.one(rp, body["run"], "route.recorded")["reason"] == REASON


# --- guard 4: the record is advice only — no handler reads it ------------------------------------

# Every record a `continue` appends as the Decision (design §6·§10.1): entries, edges and their receipts, blocks, done.
DECISION_TYPES = ("node.entered", "edge.taken", "spec.checked", "node.adopted", "run.blocked", "run.done")
ROUTE_SHORT = {"schema": 1, "choice": "core-stage1@1", "considered": ["core-stage1@1"],
               "reason": "a new --flag option", "supersedes": None}
ROUTE_LONG = {"schema": 1, "choice": "core-stage1@1", "considered": list(TABLE),
              "reason": ("not a defect (no failing behaviour), not a refactor (new behaviour), not a question; "
                         "the router could still be wrong, and the gates of the chosen graph say so. " * 3)[:512],
              "supersedes": None}
ROUTE_SUPERSEDES = {**ROUTE_SHORT, "supersedes": lf.run_id(77)}


def _route_recorded(payload: dict) -> dict:
    return lf.rec("route.recorded", payload, who=lf.actor("controller", user={"uid": 1000}))


def _genesis(route: dict | None, selected_by: str) -> list[dict]:
    bundle = lf.bundle_pinned()
    bundle["payload"]["graph"]["selected_by"] = selected_by
    head = [lf.run_created()]
    if route is not None:
        head.append(_route_recorded(route))
    return [*head, lf.policy_pinned(), bundle, lf.node_entered("i1", "spec", "spec"), lf.spec_baselined()]


def _to_verify(run: gh.Run, sha: str, result: str) -> None:
    """The worker's commit, the work → verify edge and the controller's receipt (fixture facts, as in
    test_composition)."""
    frm, to = run.active(), run.next_invocation()
    run.add(gh.tree(sha), lf.edge_taken(frm, "exited", "verify", to), gh.verify(sha, result))


def _decide(run: gh.Run) -> dict:
    """`continue`'s Decision, or what it said instead when it printed no report (kept as a column value)."""
    result = run.cont()
    if not result.stdout:
        return {"no_report": result.returncode, "stderr": result.stderr.strip()[:300]}
    return json.loads(result.stdout.splitlines()[0])["decision"]


def _replay(run: gh.Run) -> tuple[int, dict]:
    result = gh.af(run.af_bin, run.repo, "replay", "--run", run.run)
    try:
        return result.returncode, json.loads(result.stdout)
    except ValueError:
        return result.returncode, {"no_report": result.stderr.strip()[:300]}


def _drive(run: gh.Run) -> list[dict]:
    """The same facts, in the same order, for every ledger: spec → plan → work → verify fail → work → verify green →
    review (no reviewer pool: review_unavailable) → request-changes → work → verify → review approve → spec_check
    unmet → plan → work → verify → review approve → spec_check met → done. Returns `continue`'s answers."""
    sha = {k: k * 40 for k in "bcdef"}
    answers = [_decide(run)]
    run.add(lf.plan_validated())
    answers.append(_decide(run))
    _to_verify(run, sha["b"], "fail")
    answers.append(_decide(run))
    _to_verify(run, sha["c"], "green")
    answers.append(_decide(run))
    run.add(gh.review(sha["c"], "request-changes"), gh.review(sha["c"], reviewer="fixture-b"))
    answers.append(_decide(run))
    _to_verify(run, sha["d"], "green")
    answers.append(_decide(run))
    run.add(gh.review(sha["d"]), gh.review(sha["d"], reviewer="fixture-b"))
    answers.append(_decide(run))
    run.add(lf.plan_validated(rev=2, cause="rework"))
    answers.append(_decide(run))
    _to_verify(run, sha["e"], "green")
    answers.append(_decide(run))
    run.add(gh.review(sha["e"]), gh.review(sha["e"], reviewer="fixture-b"), gh.spec_met(sha["e"]),
            gh.integrity(sha["e"]))
    answers.append(_decide(run))
    return answers


def _renumber(value, removed: int | None):
    """``value`` with every seq reference renumbered as if record ``removed`` were not in the ledger: later seqs
    move down by one, and a reference to ``removed`` itself becomes a marker no ledger without it can produce."""
    if removed is None:
        return value

    def seq(n):
        if not isinstance(n, int) or isinstance(n, bool):
            return n
        return n if n < removed else ("<route.recorded>" if n == removed else n - 1)

    if isinstance(value, list):
        return [_renumber(v, removed) for v in value]
    if not isinstance(value, dict):
        return value
    out = {}
    for key, v in value.items():
        if key in ("seq", "instance"):
            out[key] = seq(v)
        elif key == "facts" and isinstance(v, list):
            out[key] = [seq(n) for n in v]
        elif key == "inputs" and isinstance(v, dict):
            out[key] = {k: seq(n) for k, n in v.items()}
        elif key == "receipt_ref" and isinstance(v, str) and v.startswith("seq:") and v[4:].isdigit():
            out[key] = f"seq:{seq(int(v[4:]))}"
        else:
            out[key] = _renumber(v, removed)
    return out


def _columns(run: gh.Run, answers: list[dict]) -> dict:
    """The run's Decision columns: every decision record (envelope without run/ts/hash chain), `continue`'s answers
    and `replay`'s recomputed columns (rows, checked, edges, final, decisions_sha256, verdict)."""
    records = run.records()
    decisions = [{k: r.get(k) for k in ("seq", "type", "task", "attempt", "actor", "payload", "schema")}
                 for r in records if r["type"] in DECISION_TYPES]
    code, replayed = _replay(run)
    return {"records": decisions, "answers": answers, "replay_rc": code,
            "replay": {k: replayed.get(k) for k in ("rows", "checked", "edges", "final", "verdict")},
            "decisions_sha256": replayed.get("decisions_sha256"),
            "route_seqs": [r["seq"] for r in records if r["type"] == "route.recorded"]}


def _without_route_row(columns: dict) -> dict:
    """A route ledger's columns as the same ledger without its `route.recorded` record would give them."""
    [removed] = columns["route_seqs"] or [None]
    out = copy.deepcopy(columns)
    out["replay"]["rows"] = [r for r in out["replay"]["rows"] if r.get("seq") != removed]
    out = {k: _renumber(v, removed) if k in ("records", "replay") else v for k, v in out.items()}
    out["decisions_sha256"] = None  # a digest over seqs: compared between ledgers of equal layout only
    out["route_seqs"] = []
    return out


def _bytes(value) -> bytes:
    return lf.canonical(value)


def _first_difference(a, b, path: str = "$") -> str | None:
    """Where two column values first differ (for the assertion message only; the guard compares bytes)."""
    if type(a) is not type(b):
        return f"{path}: {json.dumps(a)[:300]} != {json.dumps(b)[:300]}"
    if isinstance(a, dict):
        for key in sorted(set(a) | set(b), key=lambda k: (k != "records", k)):  # the ledger's records first
            if key not in a or key not in b:
                return f"{path}.{key}: only in {'the first' if key in a else 'the second'}"
            found = _first_difference(a[key], b[key], f"{path}.{key}")
            if found:
                return found
        return None
    if isinstance(a, list):
        for i, (x, y) in enumerate(zip(a, b)):
            found = _first_difference(x, y, f"{path}[{i}]")
            if found:
                return found
        return None if len(a) == len(b) else f"{path}: {len(a)} items != {len(b)} items"
    return None if a == b else f"{path}: {json.dumps(a)[:300]} != {json.dumps(b)[:300]}"


def _explain(a: dict, b: dict) -> str:
    """The first difference of two column sets, with both decision records when it is inside one."""
    where = _first_difference(a, b) or "no difference"
    found = re.match(r"\$\.records\[(\d+)\]", where)
    if found:
        i = int(found.group(1))

        def summary(r: dict) -> str:
            payload = r["payload"]
            return f"{r['type']} {payload.get('key', '')}->{payload.get('to_path', '')} {payload.get('class', '')}"

        return f"{where} ({summary(a['records'][i])} vs {summary(b['records'][i])})"
    return where


def test_the_route_record_never_changes_a_decision(af_bin: Path, tmp_path: Path):
    """원장 #102 — 유지(주장자가 쓴 진술은 라우팅 증거가 아니다)·#38 — 유지(모든 진입점이 같은 판정) — 제안 work-type-router
    §7 guard 4·M1·§3.4(INV-1·INV-2): 어떤 핸들러도 `route.recorded`를 읽지 않는다. 같은 fixture run을 `route.recorded`의
    `reason`·`considered`(그리고 `supersedes`)만 다르게 둔 ledger들과, 그 레코드가 아예 없는 ledger 둘(그 레코드만 뺀 것, 그리고
    `selected_by: explicit`인 명시 run)로 같은 사실을 같은 순서로 넣어 끝(`done`)까지 돌리면 Decision 열 — `continue`가 append한
    `node.entered`·`edge.taken`(key·target·facts·inputs)·`spec.checked`·`node.adopted`·`run.blocked`·`run.done`, `continue`의 답,
    `replay`의 rows·checked·edges·final — 이 바이트 단위로 같다. 레코드가 없는 ledger와는 그 레코드의 행을 빼고 뒤 seq를 하나씩
    당긴 투영으로 비교한다(seq 자리 외에는 투영하지 않는다)."""
    repo = gh.repo(af_bin, tmp_path)
    ledgers = {
        "route_short": _genesis(ROUTE_SHORT, "agent"),
        "route_long": _genesis(ROUTE_LONG, "agent"),
        "route_supersedes": _genesis(ROUTE_SUPERSEDES, "agent"),
        "route_removed": _genesis(None, "agent"),
        "explicit": _genesis(None, "explicit"),
    }
    assert ledgers["route_removed"] == [r for r in ledgers["route_short"] if r["type"] != "route.recorded"]
    columns = {}
    for n, (name, records) in enumerate(ledgers.items(), start=1):
        run = gh.Run(af_bin, repo, n, records)
        columns[name] = _columns(run, _drive(run))

    # The route ledgers have the same layout: their columns, digest included, are the same bytes.
    reference = columns["route_short"]
    for name in ("route_long", "route_supersedes"):
        assert _bytes(columns[name]) == _bytes(reference), (
            f"{name} decided differently from route_short: the content of route.recorded changed a decision — "
            f"{_explain(columns[name], reference)}")
    # Without the record (only the record removed, and an explicit run): the same bytes once the record's row is
    # taken out and the later seqs move down by one.
    projected = _without_route_row(reference)
    for name in ("route_removed", "explicit"):
        theirs = dict(columns[name], decisions_sha256=None)
        assert _bytes(theirs) == _bytes(projected), (
            f"{name} decided differently from route_short: the presence of route.recorded changed a decision — "
            f"{_explain(theirs, projected)}")

    # The guard is not vacuous: the run went through every key of core-stage1 and ended done, replay reproduced it.
    assert reference["route_seqs"] == [2], reference["route_seqs"]
    assert reference["answers"][-1] == {"decision": "done"}, reference["answers"]
    keys = [r["payload"]["key"] for r in reference["records"] if r["type"] == "edge.taken"]
    assert {"baselined", "validated", "exited", "fail", "green", "request-changes", "approve", "unmet", "met"} <= set(
        keys), keys
    assert reference["replay"]["verdict"] == "reproduced" and reference["replay_rc"] == 0


# --- guard 5: the kit table and property P -----------------------------------------------------------

def _dominators(entry: str, nodes: list[str], edges: list[tuple[str, str]]) -> dict[str, set[str]]:
    preds: dict[str, set[str]] = {n: set() for n in nodes}
    for a, b in edges:
        if a in preds and b in preds:
            preds[b].add(a)
    reach, todo = {entry}, [entry]
    while todo:
        n = todo.pop()
        for a, b in edges:
            if a == n and b in preds and b not in reach:
                reach.add(b)
                todo.append(b)
    dom = {n: ({n} if n == entry else set(reach)) for n in reach}
    changed = True
    while changed:
        changed = False
        for n in reach:
            if n == entry:
                continue
            ps = [dom[p] for p in preds[n] if p in reach]
            new = {n} | (set.intersection(*ps) if ps else set())
            if new != dom[n]:
                dom[n], changed = new, True
    return dom


def _expanded(af_bin: Path, ident: str) -> tuple[dict, list[str], dict]:
    """The kit asset of ``ident`` (`<id>@<v>`): its expansion and finding codes through `decl check composition`
    (no expansion when the validator refuses it), and the declared graph as written (YAML)."""
    gid, version = ident.split("@")
    asset = REPO / "assets" / "compositions" / gid / f"{version}.yaml"
    result = dh.check(af_bin, "composition", asset)
    body = json.loads(result.stdout)
    raw = yaml.safe_load(asset.read_text(encoding="utf-8")) if asset.is_file() else {}
    return body.get("expanded") or {}, [e["code"] for e in body.get("errors", [])], raw or {}


def _property_p(core: dict, graph: dict, raw: dict) -> list[str]:
    """Why a code graph breaks P (proposal §4): every core-stage1 node with its attributes (the expansion; by name
    and kind when the validator refused the graph), the same done node, and a run-scope verify, review and
    spec_check dominating done on the declared routes (read from the YAML, independent of the validator)."""
    problems = []
    if graph.get("nodes"):
        theirs = {n["name"]: n for n in graph["nodes"]}
        same = [(n, theirs.get(n["name"]) == n) for n in core["nodes"]]
    else:
        declared = raw.get("nodes") or {}
        same = [(n, (declared.get(n["name"]) or {}).get("kind") == n["kind"]) for n in core["nodes"]]
    for node, kept in same:
        if not kept:
            problems.append(f"core-stage1 node {node['name']} ({node['kind']}) is not in the graph as in core-stage1")
            if node["kind"] == "done":
                problems.append("the done node differs from core-stage1's")
    declared = raw.get("nodes") or {}
    dones = [name for name, n in declared.items() if n.get("kind") == "done"]
    if len(dones) != 1:
        return problems + [f"the graph declares {len(dones)} done nodes"]
    edges = [(frm, to) for frm, keys in (raw.get("routes") or {}).items() for to in (keys or {}).values()]
    dom = _dominators(raw.get("entry", ""), list(declared), edges).get(dones[0], set())
    for kind in ("verify", "review", "spec_check"):
        if not any(declared[d].get("kind") == kind and declared[d].get("scope", "run") == "run" for d in dom):
            problems.append(f"no run-scope {kind} dominates done")
    return problems


def test_the_routing_table_is_the_kit_graphs_and_its_code_graphs_keep_property_p(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 5·M3·§3.3·§4·§5 V19 (a): `af composition list --routing`은 kit 자산
    `compositions/routing.yaml`의 바이트 그대로이고(쓰기 0) 그 표의 id는 kit composition 자산(= V19 내장 그래프) 넷과 정확히
    같다. 표가 `ends_in: pr`이라 말하는 코드 그래프(`core-stage1@1`·`bugfix@1`·`refactor@1`)는 모두 성질 P를 만족한다 —
    core-stage1의 노드를 속성째 모두 갖고, done 노드가 같고, run scope verify·review·spec_check가 done을 지배하며, validator
    발견 0건(V09·V10). `figure-out@1`은 보고서로 끝나므로 P 밖이고 표가 `ends_in: report`로 그렇게 말한다(그 그래프의 done
    disposition과 같다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    runtime_before = sorted(str(p) for p in _files_under(rp.common / "agent-flow"))
    listed = sh.af(rp, "composition", "list", "--routing")
    table = yaml.safe_load(listed.stdout) if listed.returncode == 0 else None
    entries = (table or {}).get("entries") or []
    ids = [e.get("id") for e in entries]
    kit = sorted(f"{p.split('/')[1]}@{p.split('/')[2][:-5]}" for p in sh.af(rp, "kit", "assets", "--list").stdout.split()
                 if p.startswith("compositions/") and p.count("/") == 2 and p.endswith(".yaml"))
    assert sorted(ids) == kit and len(ids) == len(set(ids)), (
        f"the routing table lists exactly the kit's built-in graphs: table {ids}, kit {kit} "
        f"(composition list --routing rc {listed.returncode}: {listed.stderr.strip()[:200]})")
    assert listed.stdout.encode("utf-8") == ROUTING.read_bytes()
    assert listed.stderr == ""
    assert table["schema"] == 1 and set(table) == {"schema", "entries"}, table
    assert sh.residue(rp) == before
    assert sorted(str(p) for p in _files_under(rp.common / "agent-flow")) == runtime_before

    core, core_codes, core_raw = _expanded(af_bin, "core-stage1@1")
    assert core_codes == [] and core["nodes"], core_codes
    problems = []
    for entry in entries:
        ident = entry["id"]
        assert set(entry) <= {"id", "ends_in", "use_when", "gate", "wrong_choice"}, entry
        assert entry["ends_in"] in ("pr", "report") and entry["use_when"] and entry["gate"], entry
        graph, codes, raw = _expanded(af_bin, ident)
        if codes:
            problems.append(f"{ident}: the validator reports {codes}")
        dones = [n for n in (raw.get("nodes") or {}).values() if n.get("kind") == "done"]
        disposition = dones[0].get("disposition", "pr") if len(dones) == 1 else None
        if disposition != entry["ends_in"]:
            problems.append(f"{ident}: the table says ends_in {entry['ends_in']}, its done is {disposition}")
        if entry["ends_in"] == "pr":
            problems.extend(f"{ident}: {why}" for why in _property_p(core, graph, raw))
    assert problems == [], problems
    # The candidate set of this unit (§9 5): the four kit graphs, three of them code graphs.
    assert sorted(ids) == sorted(TABLE), ids
    assert sorted(e["id"] for e in entries if e["ends_in"] == "pr") == sorted(CODE_GRAPHS)
    assert [e["id"] for e in entries if e["ends_in"] == "report"] == ["figure-out@1"]
    # The P check is not vacuous: core-stage1 with work routed past its verify (V09 in the validator) breaks it.
    skipped = copy.deepcopy(core_raw)
    skipped["routes"]["work"] = {"exited": "review"}
    assert "no run-scope verify dominates done" in _property_p(core, {}, skipped)
    assert _property_p(core, core, core_raw) == []


# --- guard 6: supersedes names an aborted run --------------------------------------------------------

def test_supersedes_must_name_an_aborted_run_of_this_repository(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 6·§3.4·§4 재선택: `supersedes`는 측정 연결용이다 — 아직 끝나지 않은
    run이나 이 저장소에 없는 run을 가리키면 rc 2 `route_supersedes_not_aborted`, 잔류 0. 앞 run을 `abort`한 뒤의 재선택만
    그 run id를 `route.recorded.supersedes`에 남긴다(run 안에서 composition을 바꾸는 경로는 없다)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    first, _ = sh.ok_start(rp, composition="core-stage1@1")
    got = _refused(rp, _route(rp, "live.json", supersedes=first["run"]), "bugfix@1", "route_supersedes_not_aborted")
    assert first["run"] in got["message"], got
    _refused(rp, _route(rp, "foreign.json", supersedes=lf.run_id(99)), "bugfix@1", "route_supersedes_not_aborted")
    assert not sh.of_type(rp, first["run"], "run.aborted")

    aborted = sh.af(rp, "abort", "--run", first["run"])
    assert aborted.returncode == 0, aborted.stdout + aborted.stderr
    body, _ = sh.ok_start(rp, "--route", str(_route(rp, "again.json", supersedes=first["run"])), composition="bugfix@1")
    assert sh.one(rp, body["run"], "route.recorded")["supersedes"] == first["run"]
    # The aborted run is untouched by the new run's statement.
    assert [r["type"] for r in sh.records(rp, first["run"])][-1] == "run.aborted"


# --- guard 7: the agent's selection is shown -------------------------------------------------------

def _archive(path: Path) -> dict[str, bytes]:
    with tarfile.open(fileobj=io.BytesIO(path.read_bytes())) as tar:
        return {m.name: tar.extractfile(m).read() for m in tar.getmembers() if m.isfile()}


def _status_row(rp, run: str) -> dict:
    result = sh.af(rp, "status", "--run", run)
    assert result.returncode in (0, 2), result.stdout + result.stderr
    return {r["run"]: r for r in sh.report(result)["runs"]}[run]


def test_an_agent_selection_shows_in_start_status_and_export(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §7 guard 7·§3.4: `selected_by`는 닫힌 enum `explicit | team_pin | agent`이고 표시·
    측정 입력이다 — `--route`로 시작한 run은 `start` 보고·`bundle.pinned.graph`·`status` 행(`composition_selected_by`)·
    `export` 사본에서 `agent`로 보이고, export 사본은 `route.recorded`를 그대로 싣는다(`--redact-free-text`면 `reason`만 digest
    표지로 바뀐다). `replay --export`는 그 run을 재현한다. 대조군: `--route` 없는 run은 지금처럼 `explicit`이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    result = _start(rp, _route(rp), "bugfix@1")
    body = _answer(result) if result.returncode else sh.report(result)
    assert (body.get("composition") or {}).get("selected_by") == "agent", body
    run = body["run"]
    assert body["route"] == _route_doc(), body.get("route")
    assert sh.one(rp, run, "bundle.pinned")["graph"]["selected_by"] == "agent"
    row = _status_row(rp, run)
    assert (row["composition"], row.get("composition_selected_by")) == ("bugfix@1", "agent"), row

    out = rp.tmp / "export.tar"
    exported = sh.af(rp, "export", "--run", run, "--out", str(out))
    assert exported.returncode == 0, exported.stdout + exported.stderr
    copy_ = [json.loads(line) for line in _archive(out)["ledger.jsonl"].splitlines()]
    assert [r["payload"]["graph"]["selected_by"] for r in copy_ if r["type"] == "bundle.pinned"] == ["agent"]
    assert [r["payload"] for r in copy_ if r["type"] == "route.recorded"] == [_route_doc()]
    replayed = sh.af(rp, "replay", "--export", str(out))
    assert replayed.returncode == 0 and json.loads(replayed.stdout)["verdict"] == "reproduced", replayed.stdout
    redacted = rp.tmp / "redacted.tar"
    assert sh.af(rp, "export", "--run", run, "--out", str(redacted), "--redact-free-text").returncode == 0
    [route] = [json.loads(line)["payload"] for line in _archive(redacted)["ledger.jsonl"].splitlines()
               if json.loads(line)["type"] == "route.recorded"]
    digest = hashlib.sha256(REASON.encode("utf-8")).hexdigest()
    assert route == {**_route_doc(), "reason": f"<redacted:free_text:sha256:{digest}>"}, route
    assert REASON.encode() not in redacted.read_bytes()

    explicit, _ = sh.ok_start(rp, composition="core-stage1@1")
    assert explicit["composition"]["selected_by"] == "explicit"
    assert not sh.of_type(rp, explicit["run"], "route.recorded")
    assert "composition_selected_by" not in _status_row(rp, explicit["run"])


# --- the team pin wins (§9 3) and a start without --route is today's start --------------------------

def test_a_route_that_disagrees_with_the_team_pin_is_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §3.1·§9 3(이번 단위의 결정): 팀 pin(`team.yaml.composition`)이 있으면 그것이
    이긴다 — `--route`의 choice가 팀 pin과 다르면 rc 2 `route_conflicts_team_pin`, 잔류 0(허용 집합·금지 플래그 없음). 팀 pin과
    같은 choice는 시작되고 `selected_by: agent`·`route.recorded`가 남는다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.team(rp, "schema: 1\ncomposition: {id: core-stage1, version: 1}\n")
    got = _refused(rp, _route(rp, choice="bugfix@1"), "bugfix@1", "route_conflicts_team_pin")
    assert "core-stage1@1" in got["message"] and "bugfix@1" in got["message"], got
    body, _ = sh.ok_start(rp, "--route", str(_route(rp, "pinned.json", choice="core-stage1@1")),
                          composition="core-stage1@1")
    assert sh.one(rp, body["run"], "bundle.pinned")["graph"]["selected_by"] == "agent"
    assert sh.one(rp, body["run"], "route.recorded")["choice"] == "core-stage1@1"


GENESIS_TYPES = ["run.created", "policy.pinned", "bundle.pinned", "leader.observed", "ws.allocated",
                 "spec.baselined", "node.entered", "attempt.reserved", "cost.call"]


def test_a_start_without_route_writes_the_records_it_wrote_before(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 제안 work-type-router §3.1(`--route`가 없으면 지금과 같다): `--route` 없는 `start`의 genesis는 이 단위
    전과 같은 레코드 열이고 `route.recorded`가 없으며 `selected_by`는 `explicit`(팀 pin이면 `team_pin`)이다. 회귀 guard —
    기준 커밋에서도 통과한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)), composition="core-stage1@1")
    assert [r["type"] for r in sh.records(rp, body["run"])] == GENESIS_TYPES
    assert sh.one(rp, body["run"], "bundle.pinned")["graph"]["selected_by"] == "explicit"
    assert body["composition"] == {"id": "core-stage1", "version": 1, "selected_by": "explicit"}
    assert "route" not in body
