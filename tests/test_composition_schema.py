"""원장 해당 없음 — 설계 §10.4: `assets/compositions/_schema.json`은 편집기 완성·조기 피드백 전용 JSON Schema이고
정본은 YAML + `af decl check composition`(제어기 V-규칙)이다. 이 시험은 스키마를 두는 조건(사용자 결정)을 확인한다:

(a) 출하 그래프 7개가 모두 스키마를 통과한다.
(b) 키·kind 변형에서 스키마와 `af decl check composition`의 판정이 일치한다(둘 다 거부 또는 둘 다 수락).
(c) 제어기만 보는 그래프 규칙 위반 변형 중 스키마가 잡는 수를 기록한다(통과·실패 조건 아님; 기대는 낮음).

하나라도 (a)·(b)가 어긋나고 올바른 스키마로 고칠 수 없으면 스키마를 버린다(A안). 스키마는 YAML에 주석·modeline을
넣지 않는다(바이트·digest_source 불변). `jsonschema` 패키지가 필요하다(tests/pyproject.toml에 선언·tests/uv.lock에 잠금 — 없으면 skip하지 않고 수집 단계에서 실패한다).
"""

from __future__ import annotations

import copy
import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import decl_helpers as dh
import jsonschema
import pytest
import yaml

REPO = Path(__file__).resolve().parent.parent
COMPOSITIONS = REPO / "assets" / "compositions"
SCHEMA_PATH = COMPOSITIONS / "_schema.json"
WORKERS = 6

SHIPPED = [
    "core-stage1/1.yaml",
    "bugfix/1.yaml",
    "refactor/1.yaml",
    "figure-out/1.yaml",
    "opt-in/parallel/1.yaml",
    "opt-in/orchestrate/1.yaml",
    "opt-in/doc-stage1/1.yaml",
    "opt-in/task-verify/1.yaml",
]


def _schema() -> dict:
    return json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))


def _validator() -> jsonschema.Draft202012Validator:
    schema = _schema()
    jsonschema.Draft202012Validator.check_schema(schema)
    return jsonschema.Draft202012Validator(schema)


def _schema_ok(data) -> bool:
    return not list(_validator().iter_errors(data))


def _load(rel: str) -> dict:
    return yaml.safe_load((COMPOSITIONS / rel).read_text(encoding="utf-8"))


def _dump(data) -> str:
    return yaml.safe_dump(data, sort_keys=False, width=10000, allow_unicode=True)


def _controller_ok(af_bin: Path, text: str, tmp_path: Path, name: str) -> bool:
    path = dh.write(tmp_path / "mutants" / f"{name}.yaml", text)
    result = dh.check(af_bin, "composition", path)
    assert result.returncode in (0, 2), (name, result.returncode, result.stderr)
    return result.returncode == 0


def _routes_form(data: dict) -> dict:
    return data if "routes" in data else None


# ---- mutant generation (deterministic: shipped order, nodes in file order) ------------------------------------

NODE_PARAM_KIND = {
    "max_tasks": "plan", "workspace": "agent_step", "prompt_ref": "agent_step", "min_approvals": "review",
    "disposition": "done", "display": "approval", "authorized_by_allowed": "approval", "ci": "approval",
    "each": "fan_out", "name": "exit",
}
PARAM_VALUE = {
    "max_tasks": 1, "workspace": "integration", "prompt_ref": "prompts/x.md", "min_approvals": 2,
    "disposition": "pr", "display": "findings", "authorized_by_allowed": ["human"], "ci": "block",
    "each": {"subgraph": "task-verify@1"}, "name": "evidenced",
}


def _edges_form(data: dict) -> dict:
    out = copy.deepcopy(data)
    routes = out.pop("routes")
    out["edges"] = [{"from": f, "key": k, "to": t} for f, keys in routes.items() for k, t in keys.items()]
    return out


def key_kind_mutants(data: dict):
    """(kind, label, mutated-dict) — keys, kinds, closed enums and value types the loader (V01·V02) decides."""
    def mut(fn):
        d = copy.deepcopy(data)
        fn(d)
        return d

    nodes = list(data["nodes"])
    # Per-node mutants cover the first node of each kind (the loader's rules are per kind, and each
    # controller call costs seconds).
    reps = list({b["kind"]: n for n, b in reversed(data["nodes"].items())}.values())[::-1]
    yield "neutral", "routes-to-edges", _edges_form(data)
    yield "unknown_top_key", "top.bogus", mut(lambda d: d.update({"bogus": 1}))
    yield "unknown_top_key", "top.Id", mut(lambda d: d.update({"Id": "x"}))
    for n in reps:
        yield "unknown_node_key", f"{n}.bogus", mut(lambda d, n=n: d["nodes"][n].update({"bogus": 1}))
        yield "misspelled_kind", f"{n}.kind+x", mut(lambda d, n=n: d["nodes"][n].update(kind=d["nodes"][n]["kind"] + "x"))
        yield "misspelled_kind", f"{n}.kind-upper", mut(lambda d, n=n: d["nodes"][n].update(kind=d["nodes"][n]["kind"].upper()))
        yield "missing_required_key", f"{n}.kind", mut(lambda d, n=n: d["nodes"][n].pop("kind"))
    for key in ("id", "version", "kind", "entry", "nodes", "routes"):
        yield "missing_required_key", f"top.{key}", mut(lambda d, key=key: d.pop(key))
    yield "missing_required_key", "top.routes+edges", mut(lambda d: d.pop("routes"))
    yield "wrong_type", "top.version=str", mut(lambda d: d.update(version="1"))
    yield "wrong_type", "top.version=0", mut(lambda d: d.update(version=0))
    yield "wrong_type", "top.id=int", mut(lambda d: d.update(id=5))
    yield "wrong_type", "top.entry=list", mut(lambda d: d.update(entry=["spec"]))
    yield "wrong_type", "top.kind=graphs", mut(lambda d: d.update(kind="graphs"))
    yield "wrong_type", "top.scope=int", mut(lambda d: d.update(scope=5))
    yield "wrong_type", "top.scope=task-on-graph", mut(lambda d: d.update(scope="task") if d["kind"] == "graph" else d.update(scope="team"))
    yield "wrong_type", "top.nodes=list", mut(lambda d: d.update(nodes=[{"kind": "spec"}]))
    yield "wrong_type", "top.routes=list", mut(lambda d: d.update(routes=["a"]))
    yield "wrong_type", "top.routes-value=str", mut(lambda d: d["routes"].update({nodes[0]: "x"}))
    yield "wrong_type", "top.routes-target=int", mut(lambda d: d["routes"][nodes[0]].update({next(iter(d["routes"][nodes[0]])): 7}))
    for n in reps:
        body = data["nodes"][n]
        yield "wrong_type", f"{n}.kind=int", mut(lambda d, n=n: d["nodes"][n].update(kind=5))
        yield "wrong_type", f"{n}.collector=str", mut(lambda d, n=n: d["nodes"][n].update(collector="yes"))
        if n == reps[0] or "phase" in body:
            yield "wrong_type", f"{n}.phase=int", mut(lambda d, n=n: d["nodes"][n].update(phase=3))
        if n == reps[0] or "rounds_max" in body:
            yield "wrong_type", f"{n}.rounds_max=bool", mut(lambda d, n=n: d["nodes"][n].update(rounds_max=True))
            yield "wrong_type", f"{n}.rounds_max=neg", mut(lambda d, n=n: d["nodes"][n].update(rounds_max=-1))
        yield "wrong_type", f"{n}.scope=other", mut(lambda d, n=n: d["nodes"][n].update(scope="sometimes"))
        yield "wrong_type", f"{n}.body=str", mut(lambda d, n=n: d["nodes"].update({n: "x"}))
        if body["kind"] == "done":
            yield "closed_enum", f"{n}.disposition=merge", mut(lambda d, n=n: d["nodes"][n].update(disposition="merge"))
        if body["kind"] == "fan_out":
            yield "closed_enum", f"{n}.each=str", mut(lambda d, n=n: d["nodes"][n].update(each="task-verify@1"))
            yield "closed_enum", f"{n}.each.extra", mut(lambda d, n=n: d["nodes"][n]["each"].update(extra=1))
            yield "closed_enum", f"{n}.each.noversion", mut(lambda d, n=n: d["nodes"][n].update(each={"subgraph": "task-verify"}))
        if body["kind"] == "exit":
            yield "closed_enum", f"{n}.name=Bad", mut(lambda d, n=n: d["nodes"][n].update(name="Bad-Name"))
        for param, kind in list(NODE_PARAM_KIND.items())[reps.index(n) % 5::5]:
            if body["kind"] != kind and param not in body:
                yield "param_on_wrong_kind", f"{n}.{param}", mut(
                    lambda d, n=n, p=param: d["nodes"][n].update({p: PARAM_VALUE[p]}))
    first = nodes[0]
    yield "node_name", f"{first}->Bad-Name", mut(
        lambda d: _rename(d, first, "Bad-Name"))
    yield "both_routes_edges", "routes+edges", mut(lambda d: d.update(edges=[]))
    edges = _edges_form(data)
    yield "edge_item", "edge.bogus", _with(edges, lambda d: d["edges"][0].update(bogus=1))
    yield "edge_item", "edge.no-to", _with(edges, lambda d: d["edges"][0].pop("to"))
    yield "edge_item", "edge.from=int", _with(edges, lambda d: d["edges"][0].update({"from": 3}))
    yield "edge_item", "edge.empty-key", _with(edges, lambda d: d["edges"][0].update(key=""))
    yield "edge_item", "edge=str", _with(edges, lambda d: d["edges"].__setitem__(0, "x"))


def _with(data, fn):
    d = copy.deepcopy(data)
    fn(d)
    return d


def _rename(d, old, new):
    d["nodes"] = {(new if k == old else k): v for k, v in d["nodes"].items()}
    if d["entry"] == old:
        d["entry"] = new
    d["routes"] = {(new if k == old else k): {kk: (new if t == old else t) for kk, t in v.items()}
                   for k, v in d["routes"].items()}


def rule_violation_mutants(data: dict, text: str):
    """(label, yaml-text) — shape-valid files the controller's graph rules (V03–V12·V14·V20·V21) refuse."""
    nodes = list(data["nodes"])
    routes = data["routes"]
    done = next((n for n, b in data["nodes"].items() if b["kind"] == "done"), None)

    def mut(fn):
        d = copy.deepcopy(data)
        fn(d)
        return _dump(d)

    yield "unreachable_node", mut(lambda d: d["nodes"].update({"orphan": {"kind": "spec", "phase": "spec_pending"}}))
    yield "edge_to_unknown_node", mut(lambda d: d["routes"][nodes[0]].update({next(iter(routes[nodes[0]])): "ghost"}))
    yield "route_from_unknown_node", mut(lambda d: d["routes"].update({"ghost": {"exited": nodes[0]}}))
    yield "entry_not_a_node", mut(lambda d: d.update(entry="ghost"))
    yield "route_key_not_emitted", mut(lambda d: d["routes"][nodes[0]].update({"bogus-key": nodes[0]}))
    yield "emit_key_without_edge", mut(lambda d: d["routes"][nodes[0]].pop(next(iter(routes[nodes[0]]))))
    if data["kind"] == "graph":
        yield "second_done", mut(lambda d: d["nodes"].update({"done2": {"kind": "done", "disposition": "pr"}}))
        yield "no_done", mut(lambda d: (d["nodes"].pop(done), d["routes"].pop(done, None)))
        yield "done_unreachable", mut(lambda d: [r.update({k: "@blocked"}) for r in d["routes"].values()
                                                 for k, t in list(r.items()) if t == done])
        yield "done_with_exit_edge", mut(lambda d: d["routes"].update({done: {"exited": nodes[0]}}))
        yield "forward_cycle", mut(lambda d: d["routes"][nodes[-2]].update({next(iter(routes[nodes[-2]])): nodes[0]}))
    review = next((n for n, b in data["nodes"].items() if b["kind"] == "review"), None)
    if review:
        yield "min_approvals_below_two", mut(lambda d: d["nodes"][review].update(min_approvals=1))
    agent = next((n for n, b in data["nodes"].items() if b["kind"] == "agent_step"), None)
    if agent and data["kind"] == "graph":
        yield "workspace_not_integration", mut(lambda d: d["nodes"][agent].update(workspace="elsewhere"))
    fan = next((n for n, b in data["nodes"].items() if b["kind"] == "fan_out"), None)
    if fan:
        yield "unknown_subgraph_ref", mut(lambda d: d["nodes"][fan].update(each={"subgraph": "nope@1"}))
    if data["kind"] == "graph":
        yield "task_scope_in_run_graph", mut(lambda d: d["nodes"][nodes[0]].update(scope="task"))
    yield "duplicate_key_id", text.replace("\nid:", "\nid: dup\nid:", 1)
    yield "merge_key", text.replace("\nnodes:\n", "\nnodes:\n  <<: {}\n", 1)


# ---- (a) ----------------------------------------------------------------------------------------------------------

def test_the_shipped_graphs_are_seven_and_the_schema_is_not_one_of_them():
    found = sorted(p.relative_to(COMPOSITIONS).as_posix() for p in COMPOSITIONS.rglob("*.yaml")
                   if p.name != "routing.yaml")
    assert found == sorted(SHIPPED), found
    assert len(found) == 8
    assert SCHEMA_PATH.is_file() and SCHEMA_PATH.suffix == ".json"
    registry = json.loads((COMPOSITIONS / "registry.json").read_text(encoding="utf-8"))
    assert "_schema" not in json.dumps(registry)


@pytest.mark.parametrize("rel", SHIPPED)
def test_every_shipped_graph_validates_against_the_schema(rel: str, af_bin: Path, tmp_path: Path):
    data = _load(rel)
    errors = [f"{'/'.join(map(str, e.absolute_path))}: {e.message}" for e in _validator().iter_errors(data)]
    assert errors == []
    # The controller agrees on the unmodified file (its own V-rules decide).
    result = dh.check(af_bin, "composition", COMPOSITIONS / rel)
    assert result.returncode == 0, (result.stdout, result.stderr)


# ---- (b) ----------------------------------------------------------------------------------------------------------

def test_schema_and_controller_agree_on_key_and_kind_mutants(af_bin: Path, tmp_path: Path):
    total = 0
    by_kind: dict[str, list[int]] = {}
    disagreements = []
    jobs = [(rel, i, kind, label, mutated)
            for rel in SHIPPED for i, (kind, label, mutated) in enumerate(key_kind_mutants(_load(rel)))]
    with ThreadPoolExecutor(WORKERS) as pool:
        verdicts = list(pool.map(
            lambda j: _controller_ok(af_bin, _dump(j[4]), tmp_path, f"{j[0].replace('/', '_')}-{j[1]}"), jobs))
    for (rel, i, kind, label, mutated), controller in zip(jobs, verdicts):
        if True:
            schema = _schema_ok(mutated)
            total += 1
            stat = by_kind.setdefault(kind, [0, 0, 0])
            stat[0] += 1
            stat[1] += schema
            stat[2] += controller
            if schema != controller:
                disagreements.append(f"{rel} [{kind}] {label}: schema={'accept' if schema else 'reject'} "
                                     f"controller={'accept' if controller else 'reject'}")
    print(f"\nSCHEMA (b) mutants={total} kinds={len(by_kind)} disagreements={len(disagreements)}")
    for kind, (n, s, c) in sorted(by_kind.items()):
        print(f"SCHEMA (b)   {kind}: n={n} schema_accepts={s} controller_accepts={c}")
    assert total >= 5 * len(SHIPPED)
    assert disagreements == []


# ---- (c) ----------------------------------------------------------------------------------------------------------

def test_record_how_many_rule_violations_the_schema_catches(af_bin: Path, tmp_path: Path):
    """A count to report, not a pass/fail condition: only the controller sees graph rules."""
    total = caught = 0
    rows = []
    not_violations = []
    jobs = []
    for rel in SHIPPED:
        data = _load(rel)
        text = (COMPOSITIONS / rel).read_text(encoding="utf-8")
        for i, item in enumerate(m for m in rule_violation_mutants(data, text) if m is not None):
            jobs.append((rel, i, item[0], item[1]))
    with ThreadPoolExecutor(WORKERS) as pool:
        verdicts = list(pool.map(
            lambda j: _controller_ok(af_bin, j[3], tmp_path, f"rule-{j[0].replace('/', '_')}-{j[1]}"), jobs))
    for (rel, i, label, body), controller_ok in zip(jobs, verdicts):
        if True:
            if controller_ok:
                not_violations.append(f"{rel} {label}")
                continue
            try:
                parsed = yaml.safe_load(body)
            except yaml.YAMLError:
                schema_ok = False
            else:
                schema_ok = _schema_ok(parsed)
            total += 1
            caught += not schema_ok
            rows.append((label, not schema_ok))
    by_label: dict[str, list[int]] = {}
    for label, c in rows:
        s = by_label.setdefault(label, [0, 0])
        s[0] += 1
        s[1] += c
    print(f"\nSCHEMA (c) rule-violation mutants refused by the controller={total} caught_by_schema={caught}")
    for label, (n, c) in sorted(by_label.items()):
        print(f"SCHEMA (c)   {label}: n={n} caught={c}")
    if not_violations:
        print(f"SCHEMA (c) accepted by the controller (not counted): {not_violations}")
    assert total > 0
