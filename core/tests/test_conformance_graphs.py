"""Hook-presence equivalence for the graphs added after the C18 scenario (design §32.x C18/C08, multi r1 §4.1 (c)):
`figure-out@1`, a run started through `--route` (`bugfix@1`), and the managed fan-out graphs `parallel@1` and
`orchestrate@1`.

`tests/test_conformance.py::test_ld_c18_…` covers `core-stage1` only. Here each graph runs the same fixture
scenario with the host registered as claude, codex, omp, pi and generic (`--hosts none`, no hook is ever fired), and
the verdict the controller reaches must not depend on which hooks exist. A hook host fires its registered hooks from
that host's own fixture payloads, at the points the host session would (claude: all nine registered hooks; codex,
omp, pi: `bind-host-worktree` from the lifecycle command output, then `spool-command-run`, as C18 does). No model is
called; the managed workers are the scripted fixtures of `test_parallel`/`test_orchestrate`.

What is compared, per graph kind:

* sequential graphs (`figure-out@1`, `--route`): projection schema 1, after renumbering the `*_seq` references the
  projection leaves alone (`_renumbered`). Hook-origin observation records are masked types (`render.submitted`,
  `session.generation`, `session.compacting`) that the controller appends to the
  ledger when it collects the hook spool: `collect_submissions`, crates/af-cli/src/interp.rs:693-830, which pushes
  `session.compacting` (:759), `session.generation` (:784) and `render.submitted` (:825) and is called from the
  controller's observation step (`collect`, :1025) on every `continue`; so they shift
  every later `seq` by a host-dependent amount. The projection renumbers its own references over the unmasked
  records but not `evidence.verify.rerun_seq`/`evidence.test_first.green.verify_seq`; `_renumbered` does.
* managed fan-out graphs (`parallel@1`, `orchestrate@1`): the branches run concurrently, so the ledger order of
  records of different tasks differs even for the same host run twice. A whole-projection comparison is therefore
  not made; `test_c3_fan_out_graphs_…` compares three things instead (see `_view`).
"""

from __future__ import annotations

import copy
import re
from pathlib import Path

import pytest

import boundary_helpers as bh
import conformance_ld as cl
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

HOSTS = ("claude", "codex", "omp", "pi", "agy", "generic")
HOOK_HOSTS = HOSTS[:-1]
NO_BINDING_HOSTS = ("agy", "generic")


# --- install with a host choice ---------------------------------------------------------------------------

def _install_for(monkeypatch, host: str) -> None:
    """The graph test modules call `sh.setup(…)` to install; this appends the host's `INSTALL_ARGS`
    (`--hosts codex` …, generic: `--hosts none`) to whatever install arguments they pass."""
    original = sh.setup
    extra = cl.INSTALL_ARGS[host]

    def patched(af_bin, tmp_path, *, files=None, install_args=()):
        return original(af_bin, tmp_path, files=files, install_args=tuple(install_args) + extra)

    monkeypatch.setattr(sh, "setup", patched)


# --- the hooks of a host session --------------------------------------------------------------------------

def _fire(rp, ws: Path, host: str, lifecycle_stdout: str, command: str, fired: dict, label: str) -> None:
    """The hook calls a `host` session makes at this point; generic and agy (no binding, nothing to fire) fire nothing. Every call must succeed (rc 0)."""
    if host in NO_BINDING_HOSTS:
        return
    ctx = {"SESSION": cl.SESSION, "HOME": str(rp.home), "CWD": str(ws)}
    out = {}
    bind = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": command, "STDOUT": lifecycle_stdout})
    out["bind-host-worktree"] = cl.run_hook(rp, "bind-host-worktree", host, bind, ws)
    spool = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": "python3 gate.py", "STDOUT": "ok\n"})
    out["spool-command-run"] = cl.run_hook(rp, "spool-command-run", host, spool, ws)
    if host == "claude":
        write = cl.payload("claude/pre_tool_use_write.json", {**ctx, "PATH": str(ws / "scratch-note.txt")})
        bash = cl.payload("claude/pre_tool_use_bash.json", {**ctx, "COMMAND": "git status"})
        post_write = {**write, "hook_event_name": "PostToolUse", "tool_response": {"filePath": str(ws / "scratch-note.txt")}}
        out["guard-host-worktree"] = cl.run_hook(rp, "guard-host-worktree", None, write, ws)
        out["guard-protected-branch"] = cl.run_hook(rp, "guard-protected-branch", None, bash, ws)
        out["worktree-tripwire"] = cl.run_hook(rp, "worktree-tripwire", None, spool, ws)
        out["comment-checker"] = cl.run_hook(rp, "comment-checker", host, post_write, ws)
        out["stop-gate"] = cl.run_hook(rp, "stop-gate", host, cl.payload("claude/stop.json", ctx), ws)
        out["session-compacting"] = cl.run_hook(rp, "session-compacting", host, {
            "session_id": cl.SESSION, "cwd": str(ws), "hook_event_name": "PreCompact", "trigger": "auto"}, ws)
        out["session-render"] = cl.run_hook(rp, "session-render", host, cl.payload(
            "claude/session_start.json", {**ctx, "SOURCE": "compact"}), ws)
    first = not fired
    fired[label] = {name: r.returncode for name, r in out.items()}
    bad = {name: (r.returncode, r.stderr.strip()[:200]) for name, r in out.items() if r.returncode != 0}
    assert not bad, (host, label, bad)
    if first:  # the first bind of a still-active run really binds the session (a done run releases its binding)
        assert cl.live_count_run(rp, ws.name.removeprefix("int-")) == 1, (host, label)
        assert len(bh.spool_records(ws)) >= 1, (host, label)


# --- the scenarios: (af_bin, root, host, monkeypatch, fired) -> {point: Cell} -----------------------------

HOOK_ORIGIN = ("render.submitted", "session.generation", "session.compacting")


def _group_rank(record: dict) -> tuple:
    """Run-scope records first, then the run's own attempt (`_run`), then each task in `task_id` order."""
    task = record.get("task")
    return (0, "") if task is None else (1, "") if task == "_run" else (2, task)


def _oids(node):
    """Every 40-hex string in a payload, in document order (what `conformance_ld.Renamer.text` renames)."""
    if isinstance(node, dict):
        for v in node.values():
            yield from _oids(v)
    elif isinstance(node, list):
        for v in node:
            yield from _oids(v)
    elif isinstance(node, str) and cl.OID.match(node):
        yield node


def _cell(rp, body, root: Path, *, concurrent: bool = False, diverged_ok: bool = False) -> dict:
    """A run read back at one point: its ledger, its replay rows and projection schema 1.

    ``concurrent``: the run fanned out. Schema 1 names git object ids by first appearance in ledger order
    (`Renamer.text`, tests/conformance_ld.py), and the digests of run files after that renaming
    (`Renamer.content`, used for the `evidence.verify` receipt) follow it. Branches append in the order they happen
    to finish, so a candidate commit would be `oid:3` in one run and `oid:5` in the next. For these runs the names
    are handed out in a canonical order instead (run scope, then `_run`, then each task by `task_id`, each in
    ledger order): equal objects still get equal names and the names no longer depend on scheduling. The
    `managed.collected.handoff_digest` (sha256 of the worker's `handoff.json`, whose `binding.sha` is the worker's
    commit oid: crates/af-cli/src/managed.rs:1119 at HEAD) gets the same treatment schema 1 gives
    `handoff.written.sha256` (`_run_file_digest`): the digest of the file after the oid renaming."""
    run = body["run"]
    records = sh.records(rp, run)
    rows = cl.replay_rows(rp.binary, rp.leader, rp.home, run, diverged_ok=diverged_ok)
    kept = [r for r in records if not cl.masked(r)]
    seeded = [oid for r in sorted(kept, key=lambda r: (_group_rank(r), r["seq"])) for oid in _oids(r["payload"])]
    original, made = cl.Renamer, []

    class Canonical(original):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, **kwargs)
            made.append(self)
            for oid in seeded:
                self.oids.setdefault(oid, f"oid:{len(self.oids)}")

    cl.Renamer = Canonical if concurrent else original
    try:
        proj = cl.projection(records, rows, root=root, run=run, run_dir=lf.run_dir(rp.common, run), ws=sh.ws_of(body))
    finally:
        cl.Renamer = original
    if concurrent:
        checkouts = {(r["task"], r["payload"]["attempt"]): Path(r["payload"]["path"])
                     for r in records if r["type"] == "managed.allocated"}
        for fact, record in zip(proj["facts"], kept):
            if record["type"] == "managed.collected":
                data = (checkouts[(record["task"], record["payload"]["attempt"])]
                        / ".agent-flow-scratch" / "handoff.json").read_bytes()
                assert cl.sha256(data) == record["payload"]["handoff_digest"], record
                fact["payload"]["handoff_digest"] = made[-1].content(data)
    return {"records": records, "rows": rows, "projection": proj, "rp": rp, "body": body, "root": root}


def _figure_out(af_bin, root: Path, host: str, mp, fired: dict) -> dict:
    import test_figure_out as tf
    _install_for(mp, host)
    rp, body, _, _ = tf._setup(af_bin, root)
    ws, run = sh.ws_of(body), body["run"]
    first = sh.cont(rp, run, extra_env=tf.HOST)
    _fire(rp, ws, host, first.stdout, f"af continue --run {run}", fired, "explore render")
    _, waiting = tf._to_decide(rp, body)
    _fire(rp, ws, host, waiting.stdout, f"af continue --run {run}", fired, "approval wait")
    points = {"approval wait": _cell(rp, body, root)}
    approved = tf._decide(rp, body, "approve", tf._token(sh.lines(waiting)["approval_command"]))
    assert approved.returncode == 0, approved.stdout + approved.stderr
    _fire(rp, ws, host, approved.stdout, f"af continue --run {run}", fired, "after approval")
    points["after approval"] = _cell(rp, body, root)
    return points


def _routed(af_bin, root: Path, host: str, mp, fired: dict) -> dict:
    """A run started with `--route` (choice `bugfix@1`): RED commit, fix, done."""
    import test_bugfix_test_first as tb
    import test_router as tr
    root.mkdir(parents=True, exist_ok=True)
    paths = rh.write_fixture(root)
    rp = sh.setup(af_bin, root, files={"gate.py": tb.GATE},
                  install_args=rh.install_args(paths) + cl.INSTALL_ARGS[host])
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(root / "spec.md", rh.SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec), "--route", str(tr._route(rp)),
                          composition="bugfix@1")
    assert sh.of_type(rp, body["run"], "route.recorded"), "the run was started through the router"
    plan = sh.plan_body()
    plan["tasks"][0]["test_first"] = {"kind": "new", "test_ids": ["test_flag"]}
    work = sh.to_work(rp, body["run"], plan, ws=sh.ws_of(body))
    rh.config(root, {})
    ws, run = sh.ws_of(body), body["run"]
    _fire(rp, ws, host, work.stdout, f"af continue --run {run}", fired, "work render")
    vh.work(rp, body, {"tests/test_flag.txt": tb.TEST}, "reproduce", attest=False)
    vh.work(rp, body, {"flag.txt": "x\n"}, "fix")
    _fire(rp, ws, host, work.stdout, f"af continue --run {run}", fired, "commit pending")
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "done"}, (host, result.stdout + result.stderr)
    _fire(rp, ws, host, result.stdout, f"af continue --run {run}", fired, "after done")
    return {"done": _cell(rp, body, root)}


def _fan_out(module: str):
    def scenario(af_bin, root: Path, host: str, mp, fired: dict) -> dict:
        import importlib
        t = importlib.import_module(module)
        _install_for(mp, host)
        rp, body = t.setup(af_bin, root)
        ws, run = sh.ws_of(body), body["run"]
        spawn = t.to_spawn(rp, body, t.SCREENS, t.FROZEN) if module == "test_orchestrate" else t.to_spawn(rp, body)
        _fire(rp, ws, host, spawn.stdout, f"af continue --run {run}", fired, "spawn")
        rc, out, err = t.done_with(t.launch(rp, body))
        assert rc == 0, (host, out + err)
        _fire(rp, ws, host, spawn.stdout, f"af continue --run {run}", fired, "after run-tasks")
        result = sh.cont(rp, run)
        assert t.decision(result) == {"decision": "done"}, (host, result.stdout.splitlines()[0][:600], result.stderr[:300])
        _fire(rp, ws, host, result.stdout, f"af continue --run {run}", fired, "after done")
        return {"done": _cell(rp, body, root, concurrent=True)}
    return scenario


EXPECTED_END = {"figure-out@1": {"approval wait": {"decision": "wait", "on": "user_decision_pending"},
                                 "after approval": {"decision": "done"}},
                "route(bugfix@1)": {"done": {"decision": "done"}}}
SEQUENTIAL = {"figure-out@1": _figure_out, "route(bugfix@1)": _routed}
FAN_OUT = {"parallel@1": _fan_out("test_parallel"), "orchestrate@1": _fan_out("test_orchestrate")}
GRAPHS = {**SEQUENTIAL, **FAN_OUT}


# --- references between records ---------------------------------------------------------------------------

def _kept(cell: dict) -> list[dict]:
    """The unmasked ledger records; projection fact `i` is the projection of `_kept(cell)[i]`."""
    kept = [r for r in cell["records"] if not cl.masked(r)]
    assert len(kept) == len(cell["projection"]["facts"])
    return kept


def _rewrite_refs(cell: dict, name) -> list[dict]:
    """The projection's facts with every reference to another record replaced by `name(i)` — `i` is the index of
    the referenced record among the unmasked records, `None` for a masked or unknown record. Schema 1 already
    renumbers `edge.taken.{facts,inputs}`, `node.entered.inputs` and `node.adopted.receipt_ref` to such indexes; it
    leaves the raw `seq` of every other reference alone: any `*_seq` field (`evidence.verify.rerun_seq`,
    `evidence.test_first…verify_seq`, `decision.opened.handoff_seq`, …) and `node.entered.cause.instance` (the
    `fan_out` entry's seq, `EntryCause::Instance(Seq)`, crates/af-core/src/record.rs:1218). Those are renumbered
    here with the same rule schema 1 uses (`conformance_ld.projection.ref`)."""
    kept = _kept(cell)
    index = {r["seq"]: i for i, r in enumerate(kept)}
    out = []
    for fact in copy.deepcopy(cell["projection"]["facts"]):
        payload = fact["payload"]

        def known(i):  # an index schema 1 already assigned (an int) or "masked"
            return name(i) if isinstance(i, int) else i

        def raw(seq):  # a raw ledger seq
            return name(index.get(seq)) if isinstance(seq, int) else seq

        def walk(node):
            if isinstance(node, dict):
                return {k: (raw(v) if k.endswith("_seq") and k != "observation_seq" and isinstance(v, int) else walk(v))
                        for k, v in node.items()}
            if isinstance(node, list):
                return [walk(v) for v in node]
            return node

        kind = fact["type"]
        if kind == "edge.taken":
            payload["facts"] = [known(i) for i in payload["facts"]]
            payload["inputs"] = {k: known(i) for k, i in payload["inputs"].items()}
        elif kind == "node.entered":
            payload["inputs"] = {k: known(i) for k, i in payload["inputs"].items()}
            if isinstance(payload.get("cause"), dict) and "instance" in payload["cause"]:
                payload["cause"] = {**payload["cause"], "instance": raw(payload["cause"]["instance"])}
        elif kind == "node.adopted" and re.fullmatch(r"seq:\d+", str(payload.get("receipt_ref"))):
            payload["receipt_ref"] = f"seq:{known(int(payload['receipt_ref'][4:]))}"
        fact["payload"] = walk(payload)
        out.append(fact)
    return out


def _renumbered(cell: dict) -> dict:
    """Projection schema 1 with every record reference expressed as the index among the unmasked records."""
    proj = cell["projection"]
    return {"schema": proj["schema"], "decisions": proj["decisions"],
            "facts": _rewrite_refs(cell, lambda i: "masked" if i is None else i)}


def _first_difference(a, b, path: str = "$") -> str | None:
    """Where two JSON values first differ (for the assertion message)."""
    if type(a) is not type(b):
        return f"{path}: {type(a).__name__} != {type(b).__name__}"
    if isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                return f"{path}.{k}: only in one side"
            if d := _first_difference(a[k], b[k], f"{path}.{k}"):
                return d
    elif isinstance(a, list):
        if len(a) != len(b):
            return f"{path}: length {len(a)} != {len(b)}"
        for i, (x, y) in enumerate(zip(a, b)):
            if d := _first_difference(x, y, f"{path}[{i}]"):
                return d
    elif a != b:
        return f"{path}: {str(a)[:80]!r} != {str(b)[:80]!r}"
    return None


# --- the runs, once per (graph, host) ---------------------------------------------------------------------

@pytest.fixture(scope="module")
def runs(af_bin: Path, tmp_path_factory):
    """`runs(graph, host) -> (points, fired hooks)`; each cell is run once and shared by the tests of this file.
    Roots have the same length for every host of a graph (render pointers name absolute run-dir paths, so
    `render.emitted` byte counts follow the root's length, not the host: tests/test_conformance.py::_done_run)."""
    base = tmp_path_factory.mktemp("graphs")
    cache: dict[tuple[str, str], tuple] = {}

    def get(graph: str, host: str) -> tuple[dict, dict]:
        if (graph, host) not in cache:
            root = base / f"g{list(GRAPHS).index(graph)}" / f"h{HOSTS.index(host)}"
            fired: dict = {}
            with pytest.MonkeyPatch.context() as mp:
                try:
                    cache[graph, host] = (GRAPHS[graph](af_bin, root, host, mp, fired), fired, None)
                except Exception as error:  # noqa: BLE001 - kept so every test of the cell reports it
                    cache[graph, host] = (None, fired, error)
        points, fired, error = cache[graph, host]
        if error is not None:
            raise error
        return points, fired

    return get


def _hook_origin(cell: dict) -> set[str]:
    return {r["type"] for r in cell["records"] if r["type"] in HOOK_ORIGIN}


def _hooks_left_a_trace(host: str, points: dict, fired: dict, expect: set[str]) -> None:
    """The guard compares a host that really ran: every hook call returned 0 and the first bind of the still-active
    run made a live binding and a spool record (`_fire`); `expect` are hook-origin records the controller collected
    into the ledger afterwards (they are the masked types, so the projection hides them and they shift later seqs)."""
    last = list(points.values())[-1]
    if host in NO_BINDING_HOSTS:
        assert not fired and not _hook_origin(last), (fired, _hook_origin(last))
        return
    assert fired, host
    assert expect <= _hook_origin(last), (host, sorted(_hook_origin(last)))


# --- C3a: sequential graphs: projection schema 1 after renumbering ----------------------------------------

@pytest.mark.parametrize("host", HOOK_HOSTS)
@pytest.mark.parametrize("graph", list(SEQUENTIAL))
def test_c3_sequential_graphs_have_one_projection_with_and_without_hooks(runs, graph: str, host: str):
    """원장 해당 없음 — 설계 §32.x C18·C08·multi r1 §4.1 (c)·K1 (a) 판정 동등성을 새 그래프로: `figure-out@1`(approval 대기 시점과 승인 뒤)과 `--route`로 시작한 `bugfix@1` run을 Claude·Codex·OMP·Pi(등록한 hook 발화)와 generic(`--hosts none`, hook 0)으로 돌리면 Decision 열과 (seq 참조를 가려지지 않은 레코드 순번으로 다시 매긴) 투영 schema 1이 같다. hook이 원장에 남기는 관측 레코드는 투영이 가리지만 뒤따르는 seq를 밀어낸다."""
    points, fired = runs(graph, host)
    base, _ = runs(graph, "generic")
    _hooks_left_a_trace(host, points, fired, {"render.submitted"} | (
        {"session.generation", "session.compacting"} if host == "claude" else set()))
    assert points.keys() == base.keys()
    for point, cell in points.items():
        want = _renumbered(base[point])
        got = _renumbered(cell)
        assert got["decisions"] == want["decisions"], (graph, host, point)
        assert got == want, (graph, host, point, _first_difference(got, want))
    # Not vacuous: the runs end where the scenario says (a wait on the user's decision, then done).
    ends = {point: cell["projection"]["decisions"][-1] for point, cell in points.items()}
    assert ends == EXPECTED_END[graph], ends


# --- C3b: fan-out graphs: what is compared when the branches run concurrently -----------------------------

# Fields masked in the per-task comparison. Every one is a digest or number of something that differs between ANY
# two runs, hooks or not, because it is derived from the run's own location or from the process that ran:
FAN_OUT_MASKED = {
    # sha256 of `<task dir>/.af-managed-task/manifest.json` (`snapshot`, crates/af-cli/src/managed.rs:360-368 at
    # HEAD, recorded at :692). That file holds the checkout's absolute path (the cell's root, the run id, the
    # `task-<run>-<task>-g<n>` directory named at :651), the task ref `refs/heads/af/<run>/<task>-a<n>/head` and the
    # kernel's `dev`/`ino` identities of the directories (read back from a run: manifest.json).
    "managed.allocated": ("manifest_digest",),
    "managed.started": (
        # sha256 of the worker's argv (managed.rs:807); the argv names the run-dir paths of the render prefix and
        # suffix files (`prefix.display()`, `suffix_path.display()`, managed.rs:740-741), which carry the run id.
        "argv_digest",
        # `std::process::id()` and its `start_time_of` (managed.rs:866-867, recorded in the `managed.started` json
        # at :895): the supervisor's pid and its start time, assigned by the kernel per process.
        "supervisor_pid", "supervisor_start"),
}
# NOT masked although an earlier research draft masked them: `managed.collected.handoff_digest` (it embeds the
# worker's commit oid and so differs per run, but `_cell` re-digests the file after the oid renaming exactly as schema
# 1 does for `handoff.written.sha256`, which makes it deterministic per task), the oid names themselves
# (canonical order, `_cell`) and the `evidence.verify` receipt digest (same renaming).


def _view(cell: dict) -> dict:
    """What the fan-out comparison reads from a run.

    * ``terminal``: the last Decision of the replayed ledger.
    * ``tasks``: the projection facts grouped by the ledger record's own `task` field, each group in ledger order,
      with the references between records rewritten as `<type>[<task>]#<n>` (n-th record of that type of that
      task) instead of a position in the whole ledger. The `task` field is the key the controller itself folds
      a branch by (`State::of_task`, crates/af-core/src/next.rs:2608-2616 at HEAD: `r.task == Some(task)`), so a group
      is exactly the history `next()` sees for that branch. The run scope has no `task` (`"None"`; the run's own
      attempt is `_run`) and is compared as a group too. Nothing is compared *across* groups by position:
      two branches' records interleave in the order their workers finish, which is not a property of the host.
    * ``merged``/``planned``: the `task` of each `integration.merged` in ledger order, and the task ids of the last
      validated plan sorted."""
    kept = _kept(cell)
    seen: dict[tuple, int] = {}
    ids = []
    for r in kept:
        key = (r["type"], r.get("task"))
        ids.append(f"{r['type']}[{r.get('task')}]#{seen.get(key, 0)}")
        seen[key] = seen.get(key, 0) + 1
    tasks: dict[str, list[dict]] = {}
    for fact in _rewrite_refs(cell, lambda i: "masked" if i is None else ids[i]):
        for field in FAN_OUT_MASKED.get(fact["type"], ()):
            assert field in fact["payload"], (fact["type"], field)
            fact["payload"][field] = "<masked>"
        tasks.setdefault(str(fact.get("task")), []).append(fact)
    plans = [r for r in cell["records"] if r["type"] == "plan.validated"]
    return {"terminal": cell["projection"]["decisions"][-1] if cell["projection"]["decisions"] else None,
            "tasks": tasks,
            "merged": [r["task"] for r in cell["records"] if r["type"] == "integration.merged" and r.get("task")],
            "planned": sorted({t["task_id"] for t in plans[-1]["payload"]["tasks"]})}


def _fan_out_problems(view: dict, base: dict) -> list[str]:
    """Every way `view` differs from `base` in the three comparisons (empty when equal)."""
    problems = []
    if view["terminal"] != {"decision": "done"} or base["terminal"] != {"decision": "done"}:
        problems.append(f"(a) terminal decision {view['terminal']} / {base['terminal']}")
    if view["tasks"].keys() != base["tasks"].keys():
        problems.append(f"(b) task groups {sorted(view['tasks'])} != {sorted(base['tasks'])}")
    for group in sorted(view["tasks"].keys() & base["tasks"].keys()):
        if view["tasks"][group] != base["tasks"][group]:
            problems.append(f"(b) task {group}: {_first_difference(view['tasks'][group], base['tasks'][group])}")
    # (c) The integration constraint. `integrate_job` (crates/af-core/src/next.rs:3377-3414 at HEAD) walks
    # `bound_plan`'s task list — sorted by `tasks.sort()` (next.rs:2603) — and hands out the first task without an
    # `integration.merged`/`integration.conflict`; the integrator (crates/af-cli/src/integrate.rs:354, merge recorded
    # at :430) merges exactly that one per round. So the merges occur in `task_id` order, whichever branch's worker
    # finished first.
    for name, v in (("run", view), ("generic", base)):
        if v["merged"] != v["planned"]:
            problems.append(f"(c) {name}: integration.merged order {v['merged']} != task_id order {v['planned']}")
    if view["merged"] != base["merged"]:
        problems.append(f"(c) merged order {view['merged']} != {base['merged']}")
    return problems


def _branches_ran(view: dict) -> None:
    """Not vacuous: both groups are real branch histories (a worker ran, its candidate was published, verified and
    merged), so the comparison covers more than the run scope."""
    assert len(view["planned"]) == 2, view["planned"]
    for task in view["planned"]:
        types = [f["type"] for f in view["tasks"][task]]
        for needed in ("managed.started", "managed.collected", "task.published", "evidence.verify", "task.evidenced"):
            assert needed in types, (task, needed, types)


@pytest.mark.parametrize("host", HOOK_HOSTS)
@pytest.mark.parametrize("graph", list(FAN_OUT))
def test_c3_fan_out_graphs_reach_done_with_the_same_per_task_history_with_and_without_hooks(runs, graph: str, host: str):
    """원장 해당 없음 — 설계 §32.x C18·C08·multi r1 §4.1 (c)·K1 (a) 판정 동등성을 managed fan-out으로: `parallel@1`·`orchestrate@1`(`--managed`, 두 task)을 Claude·Codex·OMP·Pi(등록한 hook 발화)와 generic으로 돌리면 모두 `done`에 닿는다(C1: 그 host의 등록 사본이 통합 workspace에서 dirty로 보이면 닿지 못한다). 가지가 동시에 돌아 원장 전체 순서는 같은 host를 두 번 돌려도 다르므로 (a) 마지막 Decision, (b) task_id별(레코드의 `task` 필드) 사실 열의 순서, (c) `integration.merged`가 task_id 순서임만 비교한다."""
    points, fired = runs(graph, host)
    base, _ = runs(graph, "generic")
    # claude's session-render/session-compacting hooks are collected into the ledger; codex/omp/pi bind and spool only.
    _hooks_left_a_trace(host, points, fired, {"session.generation", "session.compacting"} if host == "claude" else set())
    view, want = _view(points["done"]), _view(base["done"])
    _branches_ran(view)
    assert _fan_out_problems(view, want) == []
    assert view["terminal"] == {"decision": "done"}


def test_c3_fan_out_comparison_negative_controls_are_not_vacuous(runs):
    """원장 해당 없음 — 설계 §32.x 음성 대조군(tests/test_conformance.py::test_projection_negative_controls_change_the_projection와 같은 방식): generic `parallel@1` run의 원장을 변조해 다시 봉인하면 task별 비교가 바뀐 곳을 짚는다 — 한 task의 verify 결과(그 task 열만), 두 `integration.merged`의 순서((c)), 중간에 멈춘 run((a)). 다른 시나리오(`orchestrate@1`)도 같다고 하지 않는다. 원장은 끝에 원래대로 되돌린다."""
    points, _ = runs("parallel@1", "generic")
    reference_cell = points["done"]
    rp, body, root, run = reference_cell["rp"], reference_cell["body"], reference_cell["root"], reference_cell["body"]["run"]
    original = copy.deepcopy(reference_cell["records"])
    reference = _view(reference_cell)
    assert _fan_out_problems(reference, reference) == []

    def reread() -> dict:
        return _view(_cell(rp, body, root, concurrent=True, diverged_ok=True))

    def last(records, kind, **where):
        return max(i for i, r in enumerate(records) if r["type"] == kind
                   and all(r.get(k) == v for k, v in where.items()))

    def t1_verify_fails(records):
        records[last(records, "evidence.verify", task="t1")]["payload"]["result"] = "fail"

    def merges_swapped(records):
        a, b = (i for i, r in enumerate(records) if r["type"] == "integration.merged")
        records[a], records[b] = records[b], records[a]

    def stops_after_the_merges(records):
        del records[last(records, "integration.merged") + 1:]

    wanted = {t1_verify_fails: "(b) task t1", merges_swapped: "(c)", stops_after_the_merges: "(a)"}
    try:
        for damage, expect in wanted.items():
            records = copy.deepcopy(original)
            damage(records)
            cl.reseal(rp.common, run, records)
            problems = _fan_out_problems(reread(), reference)
            assert any(p.startswith(expect) for p in problems), (damage.__name__, problems)
            if damage is t1_verify_fails:
                assert not any("task t2" in p for p in problems), problems  # only the damaged branch is pointed at
    finally:
        cl.reseal(rp.common, run, original)
    assert reread() == reference  # restored: the ledger reads back as the reference again

    other, _ = runs("orchestrate@1", "generic")
    assert _fan_out_problems(_view(other["done"]), reference), "two different scenarios compare as equal"
