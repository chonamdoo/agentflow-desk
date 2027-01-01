"""L-D host conformance (design §32.x `feat/1b-host-conformance`; §8.2, §19
host conformance row; multi r1 §4.1–§4.5, K6·K7·K8).

The catalog C01–C24 × host lives in ``tests/fixtures/host/conformance/``;
``assets/conformance.json`` is the shipped record of what was checked and
measured and of the grades derived from it. Grades are display only: no
value here is an input of ``next()``, a gate or run admission (#295).
"""

from __future__ import annotations

import copy
import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

import boundary_helpers as bh
import conformance_ld as cl
import install_helpers as ih
import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

LD = {"pass", "not_applicable", "deferred", "no_adapter"}
LH = {"pass", "fail", "inconclusive", "unmeasured", "not_applicable"}
EXPECT = {"full", "degraded", "none"}
CHECK_IDS = [f"C{i:02d}" for i in range(1, 25)]
NODE = re.compile(r"^(?:tests/[a-z0-9_/]+\.py::test_[a-z0-9_]+|crates/[a-z0-9_/-]+\.rs::[a-z0-9_]+)$")


def _defined(node: str) -> bool:
    file, name = node.split("::")
    path = cl.REPO / file
    if not path.is_file():
        return False
    pattern = rf"^fn {name}\(" if file.endswith(".rs") else rf"^def {name}\("
    return re.search(pattern, path.read_text(encoding="utf-8"), re.M) is not None


# --- the catalog -----------------------------------------------------------------------

def test_catalog_covers_c01_to_c21_for_every_host_with_existing_guards():
    """원장 #195 — 유지(host별 실제 payload 모양이 같은 보호에 닿는가를 fixture로 고정; multi r1 C01–C21, agy C22–C24) — 설계 §32.x: 카탈로그는 C01–C24 × 여섯 host 칸을 전부 갖고, `ld: pass` 칸은 실재하는 guard를, 그 밖의 칸은 사유를 적는다(`not_applicable`은 통과가 아니다)."""
    cat = cl.catalog()
    assert cat["schema"] == 1 and tuple(cat["hosts"]) == cl.HOSTS
    assert list(cat["checks"]) == CHECK_IDS
    for cid, check in cat["checks"].items():
        assert check["title"] and check["design"], cid
        assert tuple(check["hosts"]) == cl.HOSTS, cid
        for host, cell in check["hosts"].items():
            where = f"{cid}/{host}"
            assert set(cell) <= {"expect", "ld", "lh", "guards", "note"}, where
            assert cell["expect"] in EXPECT and cell["ld"] in LD and cell["lh"] in LH, where
            if cell["ld"] == "pass":
                assert cell["guards"], where
            else:
                assert cell.get("note"), where
            if cell["ld"] == "deferred":
                assert re.search(r"PR \d+", cell["note"]), where
            for node in cell["guards"]:
                assert NODE.match(node) and _defined(node), (where, node)
    # Every host has an adapter since 1b PR 6 (§32.x feat/1b-codex-omp-adapters): no `no_adapter`
    # cell is left, and hosts that are not installed here are never claimed measured.
    for cid, check in cat["checks"].items():
        for host, cell in check["hosts"].items():
            assert cell["ld"] != "no_adapter", (cid, host)
            if host in ("omp", "pi"):
                assert cell["lh"] in ("unmeasured", "not_applicable"), (cid, host)


# --- the shipped asset -----------------------------------------------------------------

def test_conformance_asset_matches_the_catalog_and_the_kit_adapters(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x·multi r1 §4.4(등급 키 = adapter·fixture digest ↔ kit): `assets/conformance.json`의 check 상태는 카탈로그와 같고, `adapter_digest`는 이 바이너리의 adapter 선언, `fixtures_digest`는 커밋된 fixture, `delta`는 선언의 `degraded_delta`와 같으며, 측정 상태는 기록된 측정이 뒷받침한다."""
    doc = cl.asset()
    assert set(doc) == {"schema", "projection_schema", "hosts"}
    assert doc["schema"] == 1 and doc["projection_schema"] == cl.PROJECTION_SCHEMA
    assert tuple(doc["hosts"]) == cl.HOSTS
    cat = cl.catalog()
    for host, row in doc["hosts"].items():
        expected = {cid: {"ld": c["hosts"][host]["ld"], "lh": c["hosts"][host]["lh"]} for cid, c in cat["checks"].items()}
        assert row["checks"] == expected, host
        caps = cl.capabilities(af_bin, tmp_path, host)
        assert row["adapter_digest"] == cl.adapter_digest(af_bin, tmp_path, host), host
        assert (row["adapter_digest"] is None) == (caps is None), host
        assert row["fixtures_digest"] == cl.fixtures_digest(host), host
        assert row["delta"] == ([] if caps is None else caps["degraded_delta"]), host
        for m in row["measurements"]:
            assert set(m) == {"date", "check", "host_version", "binary_sha256", "n", "pass", "calls", "cost_usd",
                              "procedure", "observed"}, (host, m)
            assert re.fullmatch(r"\d{4}-\d{2}-\d{2}", m["date"]) and 0 <= m["pass"] <= m["n"], (host, m)
            assert m["check"] == "probe" or m["check"] in CHECK_IDS, (host, m)
            assert m["procedure"].startswith("python3 -m evals.host_conformance probe "), (host, m)
            assert m["cost_usd"] is None or m["cost_usd"] >= 0, (host, m)
            if m["calls"] == 0:
                assert m["cost_usd"] == 0, (host, m)
        for cid, state in expected.items():
            runs = [m for m in row["measurements"] if m["check"] == cid]
            if state["lh"] in ("pass", "fail", "inconclusive"):
                assert runs, (host, cid)
                last = runs[-1]
                verdict = ("fail" if last["pass"] < last["n"] else "pass" if last["n"] >= 3 else "inconclusive")
                assert state["lh"] == verdict, (host, cid)
            else:
                assert not runs, (host, cid)
    # Hosts that are not installed here are recorded as such, never graded from a guess.
    for host in ("omp", "pi"):
        probes = [m for m in doc["hosts"][host]["measurements"] if m["check"] == "probe"]
        assert all(m["observed"] == {"installed": False} and m["host_version"] is None for m in probes)


def test_conformance_grades_follow_the_derivation_rule(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(등급은 표시 전용; `require_host_grade` 없음) — 설계 §32.x 등급 산출: adapter 없음·역할 미가용 = `unsupported`, delta·미측정·deferred check = `degraded`, 그 밖 = `full`; `last_verified_version`은 마지막 측정의 host 버전."""
    for host, row in cl.asset()["hosts"].items():
        derived = cl.derive(row, cl.capabilities(af_bin, tmp_path, host))
        assert row["grades"] == derived["grades"], host
        assert row["measured"] == derived["measured"], host
        assert row["last_verified_version"] == derived["last_verified_version"], host
    rows = cl.asset()["hosts"]
    assert set(rows["claude"]["grades"].values()) == {"degraded"}
    assert set(rows["codex"]["grades"].values()) == {"degraded"}
    assert rows["generic"]["grades"] == {"session": "degraded", "worker": "unsupported", "reviewer": "unsupported"}
    for host in ("omp", "pi"):
        assert rows[host]["grades"] == {"session": "degraded", "worker": "degraded", "reviewer": "unsupported"}, host
    # A fully measured, complete, delta-free row would be `full`: the rule is not a constant.
    caps = cl.capabilities(af_bin, tmp_path, "claude")
    ideal = copy.deepcopy(rows["claude"])
    for state in ideal["checks"].values():
        state["ld"] = "pass" if state["ld"] == "deferred" else state["ld"]
        state["lh"] = "pass" if state["lh"] != "not_applicable" else state["lh"]
    assert set(cl.derive(ideal, caps)["grades"].values()) == {"full"}


@pytest.mark.parametrize("mutate", [
    lambda d: d.update(extra=1),
    lambda d: d["hosts"]["claude"].update(note="x"),
    lambda d: d["hosts"]["claude"]["checks"]["C01"].update(why="x"),
    lambda d: d["hosts"]["claude"]["checks"]["C01"].update(ld="passed"),
    lambda d: d["hosts"]["claude"]["grades"].update(session="good"),
    lambda d: d["hosts"].pop("pi"),
    lambda d: d["hosts"].update(devin=d["hosts"]["generic"]),
    lambda d: d.update(schema=2),
    lambda d: d["hosts"]["claude"]["checks"].pop("C21"),
    lambda d: d["hosts"]["claude"]["measurements"].append({"date": "2026-10-29"}),
], ids=["top-key", "host-key", "check-key", "ld-value", "grade-value", "missing-host", "unknown-host", "schema",
        "missing-check", "measurement-shape"])
def test_conformance_asset_is_read_strictly(af_bin: Path, tmp_path: Path, mutate):
    """원장 #300 — 유지(선언 파일의 모르는 키·오타는 기본값이 아니라 오류; G-P15 목록의 `conformance.json`) — 설계 §32.x: `af decl check conformance`는 내장 자산을 받고, 키·값·host 집합·check 집합이 어긋난 사본을 파일·줄과 함께 rc 2로 거부한다."""
    import decl_helpers as dh

    copy_of_asset = tmp_path / "shipped" / "conformance.json"
    copy_of_asset.parent.mkdir()
    shutil.copyfile(cl.ASSET, copy_of_asset)
    assert dh.ok(dh.check(af_bin, "conformance", copy_of_asset))["value"] == cl.asset()
    bad = cl.asset()
    mutate(bad)
    path = tmp_path / "conformance.json"
    path.write_text(json.dumps(bad, indent=1), encoding="utf-8")
    message = dh.refused(dh.check(af_bin, "conformance", path))
    assert message.startswith(f"{path}:"), message


# --- the hook layer ------------------------------------------------------------------

def _cases():
    out = []
    for name, scenario in cl.scenarios().items():
        for host in scenario["hosts"]:
            out.append(pytest.param(name, host, id=f"{name}-{host}"))
    return out


@pytest.mark.parametrize(("scenario", "host"), _cases())
def test_ld_hook_scenarios_match_per_host_expectations(af_bin: Path, tmp_path: Path, scenario: str, host: str):
    """원장 #196·#326 — 유지(exit code 부재는 0이 아니라 null; host 보고는 라우팅 전용) — 설계 §32.x hook 층 러너: host payload fixture를 설치본 `af hook`에 넣은 결과(exit code·stdout·stderr·spool·binding)가 host별 기대값과 같다. Claude 성공 PostToolUse는 `exit_code: null`+`host_reported_success: true`, 실패는 `Exit code 7` → 7; generic은 결속할 수 없어 spool 0."""
    case = cl.scenarios()[scenario]
    problems = cl.run_scenario(af_bin, tmp_path, case, host)
    assert problems == [], "\n".join(problems)


@pytest.mark.parametrize("scenario", [n for n, s in cl.scenarios().items() if "partial" in s])
def test_ld_hook_fixtures_share_the_partial_record_across_adapters(af_bin: Path, tmp_path: Path, scenario: str):
    """원장 #195 — 유지(host마다 다른 payload가 같은 부분 레코드로; R12 K4 규칙 7) — 설계 §32.x: 한 시나리오의 host fixture(Claude·Codex 캡처·OMP·Pi shim·generic)는 `(event class, tool.class, command, paths)`가 같다."""
    import host_cli as hc

    case = cl.scenarios()[scenario]
    ctx = {"WS": "int-x", "WS_PATH": str(tmp_path), "LEADER": str(tmp_path), "HOME": str(tmp_path),
           "LIFECYCLE": "status_json: {}\n", "SESSION": cl.SESSION}
    expected = cl.fill(case["partial"], ctx)
    seen = 0
    for host in cl.HOSTS:
        if host not in case["hosts"]:
            continue
        step = case["hosts"][host]["steps"][0]
        event = hc.normalize(af_bin, tmp_path, host, cl.payload(step["fixture"], cl.step_values(step, ctx)))
        partial = {"event_class": "post_tool_or_failure" if event["event"] in ("post_tool", "post_tool_failure")
                   else event["event"], "tool_class": event["tool"]["class"], "command": event["command"],
                   "paths": event["paths"]}
        assert partial == expected, host
        seen += 1
    assert seen >= 2


@pytest.mark.parametrize("host", ("claude", "codex"))
def test_ld_c20_registered_commands_reach_binding_and_spool(af_bin: Path, tmp_path: Path, host: str):
    """원장 #195 — 유지(matcher는 host 셸 tool 이름의 정확 일치; 무발화는 설치 → 발화 → spool 도착으로 검증, multi r1 C20) — 설계 §32.x C20 L-D: install이 등록한 명령 문자열(Claude `.claude/settings.local.json`, Codex `.codex/hooks.json`)을 host처럼 `/bin/sh -c`로 실행하면 bind가 binding을, spool이 ws spool 레코드를 남긴다(Codex는 lifecycle receipt 줄로 결속, #327)."""
    repo, run = cl.setup(af_bin, tmp_path, host)
    file = ".claude/settings.local.json" if host == "claude" else ".codex/hooks.json"
    settings = json.loads((repo.leader / file).read_text(encoding="utf-8"))
    by_name = {}
    for group in settings["hooks"]["PostToolUse"]:
        for h in group["hooks"]:
            for name in ("bind-host-worktree", "spool-command-run"):
                if f"hook {name}" in h["command"]:
                    by_name[name] = (group.get("matcher", ""), h["command"])
    assert {"bind-host-worktree", "spool-command-run"} <= set(by_name)
    ctx = cl.context(repo, run)

    def fire(name: str, data: dict) -> subprocess.CompletedProcess[bytes]:
        matcher, command = by_name[name]
        # An absent matcher is every tool (Claude hooks reference); otherwise an exact alternation (#195).
        assert matcher in ("", "*") or re.fullmatch(matcher, data["tool_name"]), (matcher, data["tool_name"])
        return subprocess.run(["/bin/sh", "-c", command], cwd=run.path, env=ih.env(repo.home),
                              input=json.dumps(data).encode(), capture_output=True, timeout=60, check=False)

    fixture = cl.BIND_FIXTURE[host]
    bind = cl.payload(fixture, {**ctx, "COMMAND": f"af status --worktree {run.ws}", "CWD": str(run.path),
                                "STDOUT": ctx["LIFECYCLE"] + ctx["RECEIPT_STATUS"]})
    assert fire("bind-host-worktree", bind).returncode == 0
    assert cl.live_count(repo, run) == 1
    spool = cl.payload(fixture, {**ctx, "COMMAND": "echo af-conformance-probe",
                                 "CWD": str(run.path), "STDOUT": "af-conformance-probe\n"})
    assert fire("spool-command-run", spool).returncode == 0
    records = bh.spool_records(run.path)
    assert len(records) == 1 and records[0]["argv"] == ["echo", "af-conformance-probe"]
    assert records[0]["host"] == host


def test_ld_c01_generic_install_registers_no_host(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.2 generic 열(등록 없음)·§32.x C01 generic: `--hosts none` 설치는 host 등록 파일을 만들지 않고 kit.json `hooks.hosts`가 비어 있다."""
    repo, _ = cl.setup(af_bin, tmp_path, "generic")
    assert not (repo.leader / ".claude" / "settings.local.json").exists()
    assert ih.kit_json(repo.leader)["hooks"]["hosts"] == []


# --- projection schema 1 -----------------------------------------------------------------

def _variant(records: list[dict], host: str | None) -> list[dict]:
    """Host columns only: actor, host_compat, a hook spool record and a host cost."""
    out = []
    for r in copy.deepcopy(records):
        r["actor"] = lf.actor("human", host=host, host_version="9.9" if host else None,
                              session_id="s-" + (host or "none"), user={"uid": 1000})
        if r["type"] == "run.created":
            r["payload"]["host_compat"] = {"host": host or "generic", "registered": host is not None,
                                           "observed": host, "roles": [], "grade": None,
                                           "last_verified_version": None}
        out.append(r)
    if host:
        out += [lf.evidence_command(["pytest", "-q"], None, host=host), lf.cost_call("h1", kind="host")]
    return out


def test_projection_schema_1_masks_host_columns_and_renumbers(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x 투영 schema 1·multi r1 §4.1 (c): host 열(actor·`host_compat`·hook spool 레코드)만 다른 ledger는 같은 투영(Decision 열 + 재부여 fact 열)을 갖고, seq 참조는 새 번호로 바뀐다."""
    repo = tmp_path / "repo"
    lf.make_repo(repo)
    ih.ok_install(af_bin, repo, tmp_path)
    base = lf.base_run() + [lf.provider_error("c1"), lf.cost_call("c2")]
    projections = {}
    for i, host in enumerate((None, "claude", "codex")):
        run = lf.run_id(200 + i)
        lf.write_run(repo / ".git", run, _variant(base, host))
        records = lf.read_records(lf.run_dir(repo / ".git", run) / "ledger.jsonl")
        rows = cl.replay_rows(ih.installed_binary(repo), repo, tmp_path, run)
        projections[host] = cl.projection(records, rows, root=tmp_path, run=run)
    assert projections[None] == projections["claude"] == projections["codex"]
    facts = projections[None]["facts"]
    assert facts[0]["type"] == "run.created" and "host_compat" not in facts[0]["payload"]
    assert all("actor" not in f["payload"] for f in facts)
    assert "cost.call" not in {f["type"] for f in facts}
    assert projections[None]["schema"] == 1 and projections[None]["decisions"]


def _done_run(af_bin: Path, tmp: Path, host: str) -> tuple[bh.Repo, dict]:
    """The C18 scenario: start → plan → work → verify → two fixture reviewers → done."""
    tmp.mkdir()
    paths = rh.write_fixture(tmp)
    extra = cl.INSTALL_ARGS[host]
    rp = sh.setup(af_bin, tmp, files={"gate.py": rh.PASS_GATE}, install_args=rh.install_args(paths) + extra)
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml", rh.profile_yaml())
    spec = sh.write(tmp / "spec.md", rh.SPEC)
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(spec))
    work = sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    if host not in ("generic", "agy"):
        # The session binds from the real `continue` output and its test run is spooled.
        ws = sh.ws_of(body)
        ctx = {"SESSION": cl.SESSION, "HOME": str(rp.home), "CWD": str(ws)}
        bind = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": f"af continue --run {body['run']}",
                                                  "STDOUT": work.stdout})
        assert cl.run_hook(rp, "bind-host-worktree", host, bind, ws).returncode == 0
        assert cl.live_count_run(rp, body["run"]) == 1, host
        spool = cl.payload(cl.BIND_FIXTURE[host], {**ctx, "COMMAND": "python3 gate.py", "STDOUT": "ok\n"})
        assert cl.run_hook(rp, "spool-command-run", host, spool, ws).returncode == 0
        assert len(bh.spool_records(ws)) == 1
    _, result = rh.to_review(rp, body, rh.config(tmp, {}))
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    return rp, body


def test_ld_c18_claude_and_generic_runs_reach_done_with_one_projection(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x C18·C08·multi r1 §4.1 (c)·K1 (a) 판정 동등성: 같은 시나리오를 Claude·Codex·OMP(hook 발화·spool)와 agy(`--hosts agy` 등록만 — 결속·spool 없음)·generic(`--hosts none`, hook 0)으로 돌리면 모두 `done`에 닿고 투영 schema 1이 같다."""
    projections = {}
    for i, host in enumerate(("claude", "codex", "omp", "agy", "generic")):
        # Equal-length roots: render pointers name absolute run-dir paths (§34 r1 8, #111 P3),
        # so `render.emitted` byte counts follow the root's length, not the host.
        root = tmp_path / f"host{i}"
        rp, body = _done_run(af_bin, root, host)
        records = vh.records(rp, body)
        rows = cl.replay_rows(rp.binary, rp.leader, rp.home, body["run"])
        projections[host] = cl.projection(records, rows, root=root, run=body["run"],
                                          run_dir=lf.run_dir(rp.common, body["run"]), ws=sh.ws_of(body))
        if host not in ("generic", "agy"):
            # The hooks really ran (bind, then spool); 1a never collects the spool into the
            # ledger, so the masked `evidence.command{source: hook}` rule has nothing to drop here.
            assert len(bh.spool_records(sh.ws_of(body))) == 1
    assert projections["claude"]["decisions"][-1] == {"decision": "done"}
    assert projections["claude"] == projections["generic"] == projections["codex"] == projections["omp"]
    assert projections["agy"] == projections["generic"]


def test_projection_negative_controls_change_the_projection(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x 음성 대조군·multi r1 §4.1: tree evidence·보안 digest·`done` 전제(review)·verify 결과·handoff 내용(run 범위 sha 밖)을 변조한 ledger의 투영은 기준과 다르다(투영이 판정 입력을 가리지 않는다)."""
    rp, body = _done_run(af_bin, tmp_path / "base", "generic")
    run = body["run"]
    original = vh.records(rp, body)

    def project() -> dict:
        records = vh.records(rp, body)
        rows = cl.replay_rows(rp.binary, rp.leader, rp.home, run, diverged_ok=True)
        return cl.projection(records, rows, root=tmp_path / "base", run=run,
                             run_dir=lf.run_dir(rp.common, run), ws=sh.ws_of(body))

    reference = project()

    def last(records, kind):
        return max(i for i, r in enumerate(records) if r["type"] == kind)

    def tree_sha(records):
        records[last(records, "evidence.tree")]["payload"]["sha"] = "e" * 40

    def security(records):
        records[0]["payload"]["security_digest"] = "f" * 64

    def drop_review(records):
        del records[last(records, "evidence.review")]

    def verify_fail(records):
        i = next(i for i, r in enumerate(records) if r["type"] == "evidence.verify" and r["payload"].get("result") == "green")
        records[i]["payload"]["result"] = "fail"

    handoff_file = sh.ws_of(body) / ".agent-flow-scratch" / "handoff.json"
    handoff_bytes = handoff_file.read_bytes()

    def handoff_content(records):
        # A content change beyond the run-scoped sha must survive the digest renaming.
        changed = handoff_bytes.replace(b'"the work"', b'"other work"')
        assert changed != handoff_bytes
        handoff_file.write_bytes(changed)
        records[last(records, "handoff.written")]["payload"]["sha256"] = cl.sha256(changed)

    for damage in (tree_sha, security, drop_review, verify_fail, handoff_content):
        records = copy.deepcopy(original)
        damage(records)
        cl.reseal(rp.common, run, records)
        assert project() != reference, damage.__name__
        handoff_file.write_bytes(handoff_bytes)
    cl.reseal(rp.common, run, original)
    assert project() == reference


# --- start, status card, doctor --------------------------------------------------------

def test_start_records_available_roles_and_the_asset_grade(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(등급은 표시만, run 허용 불변) — 설계 §32.x `start`: `run.created.host_compat`의 `roles`는 adapter 선언의 가용 역할, `grade`는 그 역할 등급의 최솟값, `last_verified_version`은 자산 값이다."""
    rows = cl.asset()["hosts"]
    for host in ("claude", "codex", "omp", "generic"):
        tmp = tmp_path / host
        tmp.mkdir()
        rp = sh.setup(af_bin, tmp, install_args=cl.INSTALL_ARGS[host])
        body, _ = sh.ok_start(rp)
        compat = sh.one(rp, body["run"], "run.created")["host_compat"]
        caps = cl.capabilities(af_bin, tmp, host)
        roles = [r for r in cl.ROLES if caps["roles"][r]["available"]]
        assert compat["host"] == host and compat["roles"] == roles
        grade = min((rows[host]["grades"][r] for r in roles), key=cl.GRADE_ORDER.__getitem__)
        assert compat["grade"] == grade
        assert compat["last_verified_version"] == rows[host]["last_verified_version"]


def _doctor(af_bin: Path, cwd: Path, home: Path) -> tuple[int, dict | None, str]:
    result = ih.run(af_bin, "doctor", cwd=cwd, home=home)
    body = json.loads(result.stdout) if result.stdout.strip() else None
    assert result.stdout.count("\n") <= 1
    return result.returncode, body, result.stderr


def test_doctor_reports_conformance_read_only(af_bin: Path, tmp_path: Path):
    """원장 #295 — 유지(host 진단은 표시만·host 설정 읽기 전용) — 설계 §32.x `doctor` 골격: 다섯 host의 등록·등급·측정 행을 쓰기 0으로 보이고, 등록 host가 `full` 미만이면 warning(rc 1), 등록 host가 없으면 conformance warning 0(§32.x `feat/1b-doctor` 뒤 다른 점검의 warning은 별개), 저장소 밖은 rc 2."""
    rp = sh.setup(af_bin, tmp_path / "claude")
    before = ih.tree_state(rp.leader)
    code, body, _ = _doctor(af_bin, rp.leader, rp.home)
    assert ih.tree_state(rp.leader) == before
    assert code == 1
    doctor = body["doctor"]
    assert doctor["installed"] is True
    hosts = {h["host"]: h for h in doctor["conformance"]["hosts"]}
    assert tuple(hosts) == cl.HOSTS
    rows = cl.asset()["hosts"]
    for host, h in hosts.items():
        assert h["registered"] is (host == "claude")
        assert h["adapter"] is (rows[host]["adapter_digest"] is not None) and h["stale"] is False
        assert {r: v["grade"] for r, v in h["roles"].items()} == rows[host]["grades"]
        assert h["measured"] == rows[host]["measured"]
        assert h["last_verified_version"] == rows[host]["last_verified_version"]
    assert any(w.startswith("claude: ") and "never block a run" in w for w in doctor["warnings"])

    none = sh.setup(af_bin, tmp_path / "none", install_args=("--hosts", "none"))
    code, body, _ = _doctor(af_bin, none.leader, none.home)
    # §32.x `feat/1b-doctor`: other checks (reviewers, pins …) may warn; no conformance row does.
    assert not [c for c in body["doctor"]["checks"] if c["id"] in ("host.grade", "host.stale_row")]

    bare = tmp_path / "bare"
    lf.make_repo(bare)
    code, body, _ = _doctor(af_bin, bare, tmp_path)
    assert code == 1 and body["doctor"]["installed"] is False

    outside = tmp_path / "outside"
    outside.mkdir()
    code, body, stderr = _doctor(af_bin, outside, tmp_path)
    assert code == 2 and body is None and stderr
