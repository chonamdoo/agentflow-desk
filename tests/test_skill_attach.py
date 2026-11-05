"""Skill staging, list, show, check and the status card (design §6 `skill *`, §11 R14; §20.2 PR 16; skill-sources r1 §3.1·§5·§8).

`af skill attach <name> --node <path> [--composition <id@ver>] [--local]
[--dry-run]`, `af skill detach …` and `af skill add <path> [--node <path>]
[--dry-run]` are the staging layer: one `SkillChange` (ops, warnings,
errors, resolved node sets before/after, budget, treatment before/after) is
computed on the declaration digest it previews and — without `--dry-run` —
appended to `<common>/agent-flow/skills-staging.json` in one CAS. Nothing
else is written: not the leader, not the installation, not a run. The next
`start` applies the staged declaration to its own bundle only.

`af skill list|show|check` read the declarations (team ∪ local ∪ staging ∪
placement) with the same resolver `start` runs and write nothing.

The guards drive the installed binary of a fixture repository and read only
what it leaves on disk; nothing imports the implementation.
"""

from __future__ import annotations

import hashlib
import json
import re
import shutil
import subprocess
import threading
from pathlib import Path

import pytest

import boundary_helpers as bh
import graph_helpers as gh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

STAGING = "skills-staging.json"
STAGING_LOCK = "skills-staging.lock"
SPEC_ONE = "# SPEC\n\n- S1: adds a --flag option (verify: test test_flag)\n"
BODY = "---\nname: house-rules\ndescription: house rules\n---\n# House rules\n\nAlways write the test first.\n"


def _skill(rp: bh.Repo, *args: str, cwd: Path | None = None, extra_env: dict | None = None):
    return sh.af(rp, "skill", *args, cwd=cwd, extra_env=extra_env)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def _staging_path(rp: bh.Repo) -> Path:
    return rp.common / "agent-flow" / STAGING


def _staging(rp: bh.Repo) -> list[dict]:
    path = _staging_path(rp)
    if not path.exists():
        return []
    doc = json.loads(path.read_text("utf-8"))
    assert doc["schema"] == 1
    return doc["entries"]


def _outside_staging(rp: bh.Repo) -> dict:
    """Everything a staging verb must not touch: the leader (with its git dir) and HOME, minus the staging pair."""
    state = ih.tree_state(rp.tmp, skip=("toolbin",))
    for name in (STAGING, STAGING_LOCK):
        state.pop(f"leader/.git/agent-flow/{name}", None)
    return state


def _local(rp: bh.Repo, name: str, body: str | bytes = BODY, *, tier: str = "local-skills",
           manifest: str | None = None) -> Path:
    """Place a skill directory (placement registers, never attaches — #109)."""
    directory = rp.leader / ".agent-flow" / tier / name
    directory.mkdir(parents=True, exist_ok=True)
    data = body.encode() if isinstance(body, str) else body
    (directory / "SKILL.md").write_bytes(data)
    if manifest is not None:
        (directory / "manifest.yaml").write_text(manifest, encoding="utf-8")
    return directory


def _check(rp: bh.Repo, code: int = 0) -> dict:
    return _json(_skill(rp, "check"), code)


def _codes(items: list[dict]) -> list[str]:
    return [i["code"] for i in items]


def _bundle(rp: bh.Repo, run: str) -> dict:
    return sh.one(rp, run, "bundle.pinned")


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


# --- the staging layer --------------------------------------------------------------------


def test_skill_attach_is_staged_without_leader_write_and_next_start_pins_it(af_bin: Path, tmp_path: Path):
    """원장 #109 — 변경(배치 = 등록일 뿐 활성 아님: `local-skills/<name>/`는 `af skill attach`가 staging 층에 선언해야 다음 `start`가 노드에 pin) — 설계 §11 R14·skill-sources r1 §3.1·§5(staging = pending 선언, leader 쓰기 0, `start`는 자기 bundle에만 pin하고 staging을 소비하지 않는다)."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    # Placement alone attaches nothing.
    unattached, _ = sh.ok_start(rp)
    assert _bundle(rp, unattached["run"])["skills_placements"] == {}
    _abort(rp, unattached["run"])
    before = _outside_staging(rp)

    digest = _check(rp)["declaration_digest"]
    preview = _json(_skill(rp, "attach", "house-rules", "--node", "work", "--dry-run"))
    assert preview["change"] == "skill" and preview["verb"] == "attach"
    assert preview["dry_run"] is True and preview["applies"] == "preview"
    assert preview["expected_declaration_digest"] == digest
    assert preview["composition"] == "core-stage1@1"
    assert [(o["op"], o["name"], o["node"], o["scope"]) for o in preview["ops"]] == [
        ("attach", "house-rules", "work", "team")]
    assert preview["resolved"]["before"].get("work", []) == []
    [after] = preview["resolved"]["after"]["work"]
    sha = hashlib.sha256(BODY.encode()).hexdigest()
    assert (after["name"], after["tier"], after["sha256"], after["cause"]) == ("house-rules", "local", sha,
                                                                               "attached:local")
    assert preview["treatment"]["before"] != preview["treatment"]["after"]
    assert preview["budget"]["after"]["work"] == len(BODY.encode())
    assert "house-rules" in preview["preview"] and "work" in preview["preview"]
    assert preview["errors"] == []
    assert _staging(rp) == [] and _outside_staging(rp) == before

    staged = _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    assert staged["dry_run"] is False and staged["applies"] == "staged" and staged["staged"] == [1]
    [entry] = _staging(rp)
    assert (entry["op"], entry["name"], entry["node"], entry["scope"]) == ("attach", "house-rules", "work", "team")
    assert entry["expected_declaration_digest"] == digest and entry["content_digest"] is None
    assert _outside_staging(rp) == before  # leader, its git dir and HOME unchanged

    started, _ = sh.ok_start(rp)
    pin = _bundle(rp, started["run"])
    assert pin["skills_placements"]["work"][0][:2] == ["house-rules", sha]
    assert pin["skills"]["house-rules"]["tier"] == "local"
    assert pin["skills"]["house-rules"]["eval_status"] == "custom"
    assert pin["graph"]["eval_status"]["custom"]["cause"] == "attach_overlay"
    assert pin["graph"]["eval_status"]["custom"]["overlay"]["staging"] == {"seq_max": 1}
    copy = lf.run_dir(rp.common, started["run"]) / "bundle" / "skill-house-rules.md"
    assert copy.read_bytes() == BODY.encode()
    assert any(b["code"] == "W-SKILL-STAGED" for b in started["banners"])
    assert len(_staging(rp)) == 1  # start never consumes staging (apply is 1b)
    # The run's pin is the run's: a later staging change does not touch it.
    _json(_skill(rp, "detach", "house-rules", "--node", "work"))
    assert _bundle(rp, started["run"]) == pin


def test_attached_skill_bodies_are_in_render_output_byte_exact(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.3 R14 K-S16(P3: attach 본문은 prefix에 pin 순서대로 구분자 사이에 바이트 그대로) · §6 `af render --task` 재구성 경로(token이 있으면 기록된 digest와 같은 바이트, 없으면 빈 출력 #232)."""
    rp = sh.setup(af_bin, tmp_path)
    second = "# Second\n\nno trailing newline"
    _local(rp, "house-rules")
    _local(rp, "second", second)
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    _json(_skill(rp, "attach", "second", "--node", "work"))
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, SPEC_ONE)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    emitted = sh.of_type(rp, run, "render.emitted")[-1]["payload"]
    rendered = (rp.common / "agent-flow" / emitted["render_ref"]["path"]).read_bytes()
    assert hashlib.sha256(rendered).hexdigest() == emitted["render_digest"]
    a = hashlib.sha256(BODY.encode()).hexdigest()
    b = hashlib.sha256(second.encode()).hexdigest()
    first_block = (f"<<<skill house-rules {a} {len(BODY.encode())}>>>\n".encode() + BODY.encode()
                   + f"<<<end skill house-rules {a}>>>\n".encode())
    second_block = (f"<<<skill second {b} {len(second.encode())}>>>\n".encode() + second.encode() + b"\n"
                    + f"<<<end skill second {b}>>>\n".encode())
    assert first_block in rendered and second_block in rendered
    assert rendered.index(first_block) < rendered.index(second_block)  # pin order
    prefix = rendered[: emitted["prefix_bytes"]]
    assert first_block in prefix and second_block in prefix
    assert [s["name"] for s in emitted["skills"]] == ["house-rules", "second"]
    assert [s["sha256"] for s in emitted["skills"]] == [a, b]
    token = sh.attempt_token(rp, run)
    again = sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": token})
    assert again.returncode == 0 and again.stdout.encode() == rendered, again.stderr
    assert sh.af(rp, "render", "--task", "t1", "--run", run).stdout == ""


def test_skill_staging_is_allowed_from_bound_int_ws_and_writes_only_runtime_root(af_bin: Path, tmp_path: Path):
    """원장 #370 — 유지(staging 동사는 lifecycle 면제가 아니고 bound 자기 int ws cwd에서 허용, 쓰기는 runtime root뿐 — 진행 중 run의 pin·ledger·ws는 불변) — 설계 skill-sources r1 §5(B H-1 해소)."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    body, result = sh.ok_start(rp)
    run, ws = body["run"], sh.ws_of(body)
    bound = sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader)
    assert bound.returncode == 0, bound.stderr
    command = "af skill attach house-rules --node work"
    assert bh.allowed(rp, bh.pre_bash(command, ws)), command
    ledger = sh.ledger_path(rp, run).read_bytes()
    ws_state = ih.tree_state(ws, skip=(".agent-flow-scratch",))
    leader_state = ih.tree_state(rp.leader, skip=(".git/agent-flow/" + STAGING, ".git/agent-flow/" + STAGING_LOCK))
    staged = _json(_skill(rp, "attach", "house-rules", "--node", "work", cwd=ws))
    assert staged["staged"] == [1] and run in staged["active_runs"]
    assert sh.ledger_path(rp, run).read_bytes() == ledger
    assert ih.tree_state(ws, skip=(".agent-flow-scratch",)) == ws_state
    assert ih.tree_state(rp.leader, skip=(".git/agent-flow/" + STAGING,
                                          ".git/agent-flow/" + STAGING_LOCK)) == leader_state
    assert _bundle(rp, run)["skills_placements"] == {}
    _abort(rp, run)
    nxt, _ = sh.ok_start(rp)
    assert [p[0] for p in _bundle(rp, nxt["run"])["skills_placements"]["work"]] == ["house-rules"]


def test_staging_append_is_cas_on_the_previewed_declaration_digest(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1(A#8: staging append는 미리보기한 `expected_declaration_digest`의 CAS — 동시 호출 중 진 쪽은 rc 2 "changed since preview"·쓰기 0, 이긴 entry는 각자 직전 선언의 digest를 담는다)."""
    rp = sh.setup(af_bin, tmp_path)
    names = [f"s{i}" for i in range(6)]
    for name in names:
        _local(rp, name, f"# {name}\n")
    results: list[subprocess.CompletedProcess[str]] = [None] * len(names)  # type: ignore[list-item]

    def run(i: int) -> None:
        results[i] = _skill(rp, "attach", names[i], "--node", "work")

    threads = [threading.Thread(target=run, args=(i,)) for i in range(len(names))]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    won = [r for r in results if r.returncode == 0]
    lost = [r for r in results if r.returncode != 0]
    assert won, [r.stderr for r in results]
    for r in lost:
        assert r.returncode == 2 and "changed since preview" in (r.stdout + r.stderr), r.stdout + r.stderr
    entries = _staging(rp)
    assert [e["seq"] for e in entries] == list(range(1, len(entries) + 1)) and len(entries) == len(won)
    staging = _staging_path(rp)
    full = staging.read_bytes()
    for i, entry in enumerate(entries):
        if i == 0:
            staging.unlink()
        else:
            staging.write_bytes(lf.canonical({"schema": 1, "entries": entries[:i]}) + b"\n")
        assert entry["expected_declaration_digest"] == _check(rp)["declaration_digest"], i
    staging.write_bytes(full)


def _no_network_available() -> bool:
    try:
        probe = subprocess.run(["unshare", "-rn", "true"], capture_output=True, timeout=10, check=False)
    except (OSError, subprocess.SubprocessError):
        return False
    return probe.returncode == 0


def test_skill_cli_dry_run_writes_nothing_and_touches_no_network(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1·§7.1(`--dry-run`·`list`·`show`·`check`는 쓰기 0, staging 층은 네트워크 0): network namespace 없이도 같은 결과, 저장소·HOME·runtime root 무변경.

    The writes-nothing and same-output assertions always run. Only the
    network-namespace comparison needs an unprivileged user namespace
    (`unshare -rn`); hosts that forbid them (GitHub's Ubuntu runners,
    AppArmor userns restriction) run without it (tests/test_stack.py).
    """
    netns = _no_network_available()
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    before = ih.tree_state(rp.tmp, skip=("toolbin",))
    commands = [
        ["attach", "house-rules", "--node", "review", "--dry-run"],
        ["detach", "house-rules", "--node", "work", "--dry-run"],
        ["add", ".agent-flow/local-skills/house-rules", "--dry-run"],
        ["list", "--json"], ["list"], ["show", "house-rules"], ["check"],
    ]
    def out(r: subprocess.CompletedProcess[str]) -> tuple[int, str]:
        # The previewed op's wall-clock `ts` may cross a second between two calls.
        return r.returncode, re.sub(r'"ts":"[^"]*"', '"ts":""', r.stdout)

    for args in commands:
        plain = _skill(rp, *args)
        assert plain.returncode == 0, (args, plain.stdout, plain.stderr)
        again = _skill(rp, *args)
        assert out(again) == out(plain), (args, again.stderr)
        if netns:
            isolated = subprocess.run(["unshare", "-rn", str(rp.binary), "skill", *args], cwd=rp.leader,
                                      env=gh.env(rp.home), capture_output=True, text=True, timeout=60,
                                      check=False)
            assert out(isolated) == out(plain), (args, isolated.stderr)
        assert ih.tree_state(rp.tmp, skip=("toolbin",)) == before, args


def test_skill_commands_are_never_lifecycle_exempt(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — AGENTS.md "lifecycle 면제(`status`/`continue`/`run`/`start`)에 새 명령을 넣지 않는다" · 설계 skill-sources r1 §8.3(`skill`은 일반 명령: bound 세션에서 ws 밖 경로 인자는 막힌다)."""
    rp = sh.setup(af_bin, tmp_path)
    body, result = sh.ok_start(rp)
    ws = sh.ws_of(body)
    assert sh.bind_output(rp, result, "af start --composition core-stage1", rp.leader).returncode == 0
    outside = rp.leader / ".agent-flow" / "local-skills" / "x"
    assert not bh.allowed(rp, bh.pre_bash(f"af skill add {outside}", ws))
    assert not bh.allowed(rp, bh.pre_bash(f"cd {rp.leader} && af skill attach x --node work", ws))
    assert bh.allowed(rp, bh.pre_bash(f"cd {rp.leader} && af status", ws))


def test_unresolved_or_duplicate_attach_is_a_check_error_not_a_silent_skip(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §8.1 V22(미등록·모호 이름은 오류)·V25(같은 노드 같은 이름 중복·없는 노드 path)·V26(attach kind는 agent_step·review): `attach`·`check`·`start` 모두 rc 2, 조용한 생략 없음."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    before = _outside_staging(rp)
    unknown = _json(_skill(rp, "attach", "nope", "--node", "work"), 2)
    assert _codes(unknown["errors"]) == ["V22"] and unknown["ops"] == []
    missing_node = _json(_skill(rp, "attach", "house-rules", "--node", "nowhere"), 2)
    assert _codes(missing_node["errors"]) == ["V25"]
    wrong_kind = _json(_skill(rp, "attach", "house-rules", "--node", "verify"), 2)
    assert _codes(wrong_kind["errors"]) == ["V26"]
    for bad in (["attach", "Bad_Name", "--node", "work"], ["attach", "house-rules"],
                ["attach", "house-rules", "--node", "work", "--composition", "nope@1"]):
        assert _skill(rp, *bad).returncode == 2, bad
    assert _staging(rp) == [] and _outside_staging(rp) == before
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    duplicate = _json(_skill(rp, "attach", "house-rules", "--node", "work"), 2)
    assert _codes(duplicate["errors"]) == ["V25"] and len(_staging(rp)) == 1
    # A declaration file naming an unregistered skill is a check and start error.
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
             "attach:\n  core-stage1@1:\n    review: [ghost]\n")
    checked = _check(rp, 2)
    assert checked["ok"] is False and "V22" in _codes(checked["errors"])
    assert "ghost" in json.dumps(checked["errors"])
    assert sh.refused(sh.start(rp))["refused"] in ("unknown_skill", "declaration")
    # The same name attached to the same node by two declaration layers is V25.
    sh.team(rp, "schema: 1\nattach:\n  core-stage1@1:\n    work: [house-rules]\n")
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
             "attach:\n  core-stage1@1:\n    work: [house-rules]\n")
    dup = _check(rp, 2)
    assert "V25" in _codes(dup["errors"])
    assert sh.refused(sh.start(rp))["refused"] == "declaration"
    (rp.leader / ".agent-flow" / "skills.local.yaml").unlink()
    # A staged entry that no longer changes anything is a warning, never a block
    # (it is withdrawn by staging its opposite — no runtime-root edit, INV-9).
    stale = _check(rp)
    assert stale["ok"] is True and "W-S7" in _codes(stale["warnings"])


def test_per_skill_budget_overflow_is_an_error_and_per_node_is_a_recorded_warning(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14·skill-sources r1 §8.1 V24(inject 합 > per_skill 32 KiB는 오류, 노드 합 > per_node 128 KiB는 경고 + 기록 `render.emitted.budget.over`) · D-S5 잠정 기본값."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "huge", "# huge\n" + "x" * 32 * 1024)
    big = _json(_skill(rp, "attach", "huge", "--node", "work"), 2)
    assert _codes(big["errors"]) == ["V24"] and "per_skill" in big["errors"][0]["message"]
    assert _staging(rp) == []
    sh.team(rp, "schema: 1\npolicy_envelope:\n  render: {max_tokens: 60000}\n")
    names = [f"part-{i}" for i in range(5)]
    for i, name in enumerate(names):
        _local(rp, name, f"# {name}\n" + chr(ord("a") + i) * (27 * 1024))
        out = _json(_skill(rp, "attach", name, "--node", "work"))
        if i < 4:
            assert "V24" not in _codes(out["warnings"]), i
    assert "V24" in _codes(out["warnings"]) and out["budget"]["after"]["work"] > 128 * 1024
    assert "V24" in _codes(_check(rp)["warnings"])
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, SPEC_ONE)))
    assert any(b["code"] == "V24" for b in body["banners"])
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    budget = sh.of_type(rp, run, "render.emitted")[-1]["payload"]["budget"]
    assert budget["over"] is True and budget["used"] > budget["per_node_max"] == 128 * 1024


TEAM_LOCKED = """schema: 1
skills:
  - {name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules, lock: true}
  - {name: tdd-core, source: repo, path: .agent-flow/project-skills/tdd-core}
attach:
  core-stage1@1:
    work: [house-rules]
"""


def test_locked_team_skill_cannot_be_shadowed_or_detached_including_its_dependency_closure(af_bin: Path,
                                                                                          tmp_path: Path):
    """원장 해당 없음 — 설계 §11 R14·skill-sources r1 §2.1 D-S1(팀 선언 이름의 local 가림은 기본 refuse, `shadowable`만 W-S2) · `lock: true` = 가림 불가 + 개인 detach 불가 + `requires_skills` 폐쇄도 같은 잠금(B M-11·A#4) · V23·V25."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules", "# house\n", tier="project-skills", manifest="requires_skills: [tdd-core]\n")
    _local(rp, "tdd-core", "# tdd\n", tier="project-skills")
    sh.team(rp, TEAM_LOCKED)
    ok = _check(rp)
    assert [(s["name"], s["cause"]) for s in ok["nodes"]["work"]] == [
        ("house-rules", "attached:team"), ("tdd-core", "dependency_of:house-rules")]
    before = _outside_staging(rp)
    for name in ("house-rules", "tdd-core"):
        refused = _json(_skill(rp, "detach", name, "--node", "work"), 2)
        assert _codes(refused["errors"]) == ["V25"], name
        assert "lock" in refused["errors"][0]["message"], refused
    assert _staging(rp) == [] and _outside_staging(rp) == before
    # A local copy of a locked name (or of its dependency) is refused, even marked shadowable.
    for name in ("house-rules", "tdd-core"):
        shadow = _local(rp, name, "# mine\n")
        checked = _check(rp, 2)
        assert "V23" in _codes(checked["errors"]) and name in json.dumps(checked["errors"]), name
        assert sh.refused(sh.start(rp))["refused"] == "declaration"
        shutil.rmtree(shadow)
    # Without lock: shadowing a team name is refused unless shadowable, which warns (W-S2) and pins `shadows`.
    sh.team(rp, TEAM_LOCKED.replace(", lock: true", ""))
    shadow = _local(rp, "tdd-core", "# mine\n")
    assert "V23" in _codes(_check(rp, 2)["errors"])
    sh.team(rp, TEAM_LOCKED.replace(", lock: true", "").replace(
        "path: .agent-flow/project-skills/tdd-core}", "path: .agent-flow/project-skills/tdd-core, shadowable: true}"))
    warned = _check(rp)
    assert "W-S2" in _codes(warned["warnings"])
    started, _ = sh.ok_start(rp)
    pinned = _bundle(rp, started["run"])["skills"]["tdd-core"]
    assert pinned["tier"] == "local" and pinned["shadows"] and pinned["shadowable"] is True
    assert pinned["sha256"] == hashlib.sha256(b"# mine\n").hexdigest()
    shutil.rmtree(shadow)


def test_detach_of_a_required_dependency_is_refused_with_the_requiring_skill_named(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §2.3 detach 규칙 (b)(남은 스킬이 `requires_skills`로 요구하는 이름의 detach는 명시 거부, 조용한 재부착 없음)·(5) 전이적 폐쇄 append(cause `dependency_of:<name>`, diamond 1회)."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "outer", "# outer\n", manifest="requires_skills: [middle, base]\n")
    _local(rp, "middle", "# middle\n", manifest="requires_skills: [base]\n")
    _local(rp, "base", "# base\n")
    _json(_skill(rp, "attach", "outer", "--node", "work"))
    work = _check(rp)["nodes"]["work"]
    assert [(s["name"], s["cause"]) for s in work] == [
        ("outer", "attached:local"), ("middle", "dependency_of:outer"), ("base", "dependency_of:outer")]
    refused = _json(_skill(rp, "detach", "base", "--node", "work"), 2)
    assert _codes(refused["errors"]) == ["V25"] and "outer" in refused["errors"][0]["message"]
    gone = _json(_skill(rp, "detach", "outer", "--node", "work"))
    assert gone["resolved"]["after"].get("work", []) == []
    # A requires_skills cycle attaches each name once (§33.9 — merge with main #30: not V25).
    _local(rp, "base", "# base\n", manifest="requires_skills: [outer]\n")
    cyclic = _json(_skill(rp, "attach", "middle", "--node", "review"))
    review = [s["name"] for s in cyclic["resolved"]["after"]["review"]]
    assert sorted(review) == ["base", "middle", "outer"] and review[0] == "middle"


def test_staged_add_registers_a_path_with_its_content_digest_and_start_refuses_drift(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1·§5(`add <path>`는 경로·내용 digest를 pending으로 기록하고 `start`는 digest가 다르면 거부(B M-9))."""
    rp = sh.setup(af_bin, tmp_path)
    directory = rp.leader / "tools" / "skills" / "linting"
    directory.mkdir(parents=True)
    (directory / "SKILL.md").write_text("# lint\n", encoding="utf-8")
    sh.commit_all(rp, "skill source")
    added = _json(_skill(rp, "add", "tools/skills/linting", "--node", "work"))
    [entry] = _staging(rp)
    assert (entry["op"], entry["name"], entry["node"], entry["path"]) == ("add", "linting", "work",
                                                                         "tools/skills/linting")
    assert entry["content_digest"] == hashlib.sha256(b"# lint\n").hexdigest()
    assert [s["name"] for s in added["resolved"]["after"]["work"]] == ["linting"]
    body, _ = sh.ok_start(rp)
    assert _bundle(rp, body["run"])["skills"]["linting"]["sha256"] == entry["content_digest"]
    _abort(rp, body["run"])
    (directory / "SKILL.md").write_text("# lint changed\n", encoding="utf-8")
    sh.commit_all(rp, "drift")
    assert "V22" in _codes(_check(rp, 2)["errors"])
    assert sh.refused(sh.start(rp))["refused"] in ("declaration", "unknown_skill")
    for bad in ("/etc", "../x", "nowhere/at-all"):
        assert _skill(rp, "add", bad).returncode == 2, bad


def test_damaged_skill_staging_is_an_error_for_every_skill_verb_and_never_empty(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다"·설계 §5 INV-8 공유 입력·V28: 손상된 `skills-staging.json`은 list·show·check·attach·detach·add 모두 rc 2, 쓰기 0, `start`도 거부."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    path = sh.write(_staging_path(rp), "{\"schema\": 1, \"entries\": [")
    damaged = path.read_bytes()
    for args in (["list"], ["list", "--json"], ["show", "house-rules"], ["check"],
                 ["attach", "house-rules", "--node", "work"], ["detach", "house-rules", "--node", "work"],
                 ["add", ".agent-flow/local-skills/house-rules"]):
        result = _skill(rp, *args)
        assert result.returncode == 2, (args, result.stdout, result.stderr)
        assert STAGING in result.stdout + result.stderr, args
    assert path.read_bytes() == damaged
    assert sh.refused(sh.start(rp))["refused"] == "declaration"


def test_skill_list_show_and_the_status_card_come_from_declarations_or_the_run_pin(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1·§3.5(`list`는 노드별 집합·cause·tier·digest·bytes, `--run`은 그 run의 pin과 `render.emitted`(delivery) — 재해석 없음; `show`는 한 스킬 전부; status 카드 `skills:` 줄은 pin·ledger 사실만)."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    _local(rp, "spare", "# spare\n")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    listed = _json(_skill(rp, "list", "--json"))
    assert listed["source"] == "next_start" and listed["pending"] == 1
    assert [(s["name"], s["tier"]) for s in listed["nodes"]["work"]] == [("house-rules", "local")]
    assert listed["unattached"] == 1
    assert {r["name"] for r in listed["registered"]} >= {"house-rules", "spare"}
    shown = _json(_skill(rp, "show", "house-rules"))
    assert shown["name"] == "house-rules" and shown["tier"] == "local"
    assert shown["path"] == ".agent-flow/local-skills/house-rules"
    assert shown["sha256"] == hashlib.sha256(BODY.encode()).hexdigest() and shown["inject"] == ["SKILL.md"]
    assert shown["attached_to"] == [{"composition": "core-stage1@1", "node": "work", "cause": "attached:local"}]
    assert _skill(rp, "show", "nope").returncode == 2
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, SPEC_ONE)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    # Later declaration changes do not change what the run shows.
    _json(_skill(rp, "attach", "spare", "--node", "work"))
    of_run = _json(_skill(rp, "list", "--run", run, "--json"))
    assert of_run["source"] == "run"
    assert [s["name"] for s in of_run["nodes"]["work"]] == ["house-rules"]
    assert of_run["nodes"]["work"][0]["delivery"] == "offered"
    status = sh.af(rp, "status", "--run", run)
    row = {r["run"]: r for r in sh.report(status)["runs"]}[run]
    card = row["skills_card"]
    assert card.startswith("skills: work 1(house-rules@") and "delivery: offered" in card
    assert "spare" not in card


# --- R14 1a termination condition (§20.2 PR 16, 1a 종료 조건 (6)) -------------------------------


def test_local_skill_staged_attach_run_reaches_done_with_digest_delivery_and_stable_prefix(af_bin: Path,
                                                                                         tmp_path: Path):
    """원장 해당 없음 — 설계 §20.2 PR 16·1a 종료 조건 (6)(R14): `core-stage1` `work`에 local 스킬 1개를 staging 층으로 attach한 run이 `done`에 닿고, `render.emitted`가 그 digest와 `delivery` 등급을 담으며, 같은 node family의 모든 attempt에서 `prefix_digest`가 동일하다.

    The run is started for real (staging attach → `start` pin → `continue`
    renders `work`, a take-over rotates the attempt). Its `bundle.pinned` and
    bundle then continue as a fixture run (its reviews are fixture facts):
    the facts a real run would observe are appended and `af continue` carries
    out every decision until `run.done` — a retry and a rework re-enter the
    `work` family with the same prefix; `af replay` reproduces it.
    """
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    _json(_skill(rp, "attach", "house-rules", "--node", "work"))
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, SPEC_ONE)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    take = sh.af(rp, "continue", "--worktree", f"int-{run}", "--take-over", cwd=rp.leader)
    assert take.returncode == 0, take.stdout + take.stderr
    assert sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"] == {"decision": "render"}
    sha = hashlib.sha256(BODY.encode()).hexdigest()
    real = sh.records(rp, run)
    emitted = [r["payload"] for r in real if r["type"] == "render.emitted"]
    work = [e for e in emitted if any(s["name"] == "house-rules" for s in e["skills"])]
    assert len(work) >= 2 and len({e["attempt"] for e in work}) >= 2, emitted
    for e in work:
        assert [(s["name"], s["sha256"]) for s in e["skills"]] == [("house-rules", sha)]
        assert e["delivery"] in ("guaranteed", "hook", "offered")
    assert len({e["prefix_digest"] for e in work}) == 1

    # The run's pins and bundle continue as a fixture run up to done.
    pinned = [r for r in gh.strip(real) if r["type"] == "bundle.pinned"]
    repo = gh.repo(af_bin, tmp_path / "fixture")
    fixture = gh.Run(af_bin, repo, 1, [lf.run_created(), lf.policy_pinned(), *pinned, *lf.to_work(),
                                       lf.attempt_reserved("t1", 1), lf.worker_started("t1", 1)])
    shutil.copytree(lf.run_dir(rp.common, run) / "bundle", lf.run_dir(repo / ".git", fixture.run) / "bundle",
                    dirs_exist_ok=True)
    assert fixture.decision() == {"decision": "render"}
    fixture.add(lf.task_failed("t1", 1, "crash"))
    assert fixture.decision() == {"decision": "render"}  # attempt 2 of the same invocation
    fixture.add(gh.tree(lf.SHA_B), lf.edge_taken(fixture.active(), "exited", "verify", fixture.next_invocation()),
                gh.verify(lf.SHA_B, "fail"))
    assert fixture.decision() == {"decision": "render"}  # verify fail → work again (same family)
    fixture.add(gh.tree(lf.SHA_C), lf.edge_taken(fixture.active(), "exited", "verify", fixture.next_invocation()),
                gh.verify(lf.SHA_C))
    assert fixture.decision() == gh.AT_REVIEW  # no pinned reviewer → empty pool
    fixture.add(gh.review(lf.SHA_C), gh.review(lf.SHA_C, reviewer="fixture-b"), gh.spec_met(lf.SHA_C),
                gh.integrity(lf.SHA_C))
    assert fixture.decision() == {"decision": "done"}
    assert fixture.types()[-1] == "run.done"
    all_work = [r["payload"] for r in fixture.records() if r["type"] == "render.emitted"
                and any(s["name"] == "house-rules" for s in r["payload"]["skills"])]
    assert len(all_work) >= 3 and len({(e["invocation"], e["attempt"]) for e in all_work}) >= 3
    assert len({e["prefix_digest"] for e in all_work}) == 1
    assert all([(s["name"], s["sha256"]) for s in e["skills"]] == [("house-rules", sha)] for e in all_work)
    code, replayed = fixture.replay()
    assert code == 0 and replayed["verdict"] == "reproduced", replayed


# --- PR 16 review (2026-10-28) -----------------------------------------------------------


def test_add_never_follows_a_symlinked_parent_out_of_the_checkout_or_into_a_host_root(af_bin: Path,
                                                                                     tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1(`add`는 checkout 안 경로만, host root 제자리 등록 불가) · PR 16 review: 경로의 모든 구성요소를 dir fd + `O_NOFOLLOW`로 열어, 부모 symlink로 checkout 밖·host 스킬 디렉터리에 닿는 `add`는 rc 2·staging 0."""
    rp = sh.setup(af_bin, tmp_path)
    outside = tmp_path / "outside" / "foo"
    outside.mkdir(parents=True)
    (outside / "SKILL.md").write_text("# outside\n", encoding="utf-8")
    host = rp.leader / ".claude" / "skills" / "bar"
    host.mkdir(parents=True)
    (host / "SKILL.md").write_text("# host\n", encoding="utf-8")
    (rp.leader / "alias").symlink_to(tmp_path / "outside", target_is_directory=True)
    (rp.leader / "hostalias").symlink_to(rp.leader / ".claude" / "skills", target_is_directory=True)
    before = _outside_staging(rp)
    for path in ("alias/foo", "hostalias/bar"):
        result = _skill(rp, "add", path, "--node", "work")
        assert result.returncode == 2, (path, result.stdout, result.stderr)
    assert _staging(rp) == [] and _outside_staging(rp) == before
    # A placement directory that is a symlink is an error too, never read through.
    (rp.leader / ".agent-flow" / "local-skills").mkdir(parents=True, exist_ok=True)
    (rp.leader / ".agent-flow" / "local-skills" / "foo").symlink_to(outside, target_is_directory=True)
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", "attach:\n  core-stage1@1:\n    work: [foo]\n")
    checked = _check(rp, 2)
    assert "outside" not in json.dumps(checked.get("nodes", {}))


def test_lock_covers_a_dependency_the_team_does_not_declare_itself(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §2.1 D-S1 · `lock` = 의존 폐포 전체 가림 불가(B M-11) · PR 16 review: 팀 `skills[]`에 개별 선언 없는 의존성도 local 가림은 V23, pin `locked: true`."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules", "# house\n", tier="project-skills", manifest="requires_skills: [base]\n")
    _local(rp, "base", "# base\n", tier="project-skills")
    sh.team(rp, "schema: 1\nskills:\n  - {name: house-rules, source: repo, "
                "path: .agent-flow/project-skills/house-rules, lock: true}\n"
                "attach:\n  core-stage1@1:\n    work: [house-rules]\n")
    assert _check(rp)["ok"] is True
    body, _ = sh.ok_start(rp)
    assert _bundle(rp, body["run"])["skills"]["base"]["locked"] is True
    _abort(rp, body["run"])
    shadow = _local(rp, "base", "# mine\n")
    checked = _check(rp, 2)
    assert "V23" in _codes(checked["errors"]) and "base" in json.dumps(checked["errors"])
    assert sh.refused(sh.start(rp))["refused"] == "declaration"
    shutil.rmtree(shadow)


def test_manifest_inject_files_are_pinned_budgeted_and_copied(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §2.8 manifest `inject[]` · §8.1 V24 · PR 16 review · §33.9(main #30 inject 모델): inject 파일 전체가 예산에 들고, SKILL.md는 `sha256`·`skill-<name>.md`, 추가 파일은 `inject[{path, sha256, bytes}]`·`skill-<name>.inject-<k>.md`로 하나씩 pin·복사된다(조용한 누락 없음)."""
    rp = sh.setup(af_bin, tmp_path)
    manifest = "inject: [SKILL.md, references/rules.md]\n"
    big = _local(rp, "big-rules", "# small\n", manifest=manifest)
    (big / "references").mkdir()
    (big / "references" / "rules.md").write_text("r" * 40 * 1024, encoding="utf-8")
    over = _json(_skill(rp, "attach", "big-rules", "--node", "work"), 2)
    assert _codes(over["errors"]) == ["V24"] and _staging(rp) == []
    shutil.rmtree(big)
    rules = _local(rp, "rules", "# rules\n", manifest=manifest)
    (rules / "references").mkdir()
    (rules / "references" / "rules.md").write_text("Rule one.\n", encoding="utf-8")
    _json(_skill(rp, "attach", "rules", "--node", "work"))
    body, _ = sh.ok_start(rp)
    pinned = _bundle(rp, body["run"])["skills"]["rules"]
    skill_md, extra = b"# rules\n", b"Rule one.\n"
    assert pinned["sha256"] == hashlib.sha256(skill_md).hexdigest() and pinned["bytes"] == len(skill_md)
    assert pinned["inject"] == [{"path": "references/rules.md", "sha256": hashlib.sha256(extra).hexdigest(),
                                 "bytes": len(extra)}]
    copies = list(rp.common.rglob("skill-rules.md"))
    assert copies and all(c.read_bytes() == skill_md for c in copies)
    injected = list(rp.common.rglob("skill-rules.inject-1.md"))
    assert injected and all(c.read_bytes() == extra for c in injected)
    (rules / "references" / "rules.md").unlink()
    _abort(rp, body["run"])
    assert "V22" in _codes(_check(rp, 2)["errors"])


def test_a_later_staged_attach_withdraws_an_earlier_staged_detach(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — INV-9(runtime root 수작업 0) · 설계 §32.x(staged entry는 반대 op로 철회) · PR 16 review: 같은 (name,node)의 attach → detach → attach는 모두 rc 0이고 최종 부착."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "house-rules")
    for verb in ("attach", "detach", "attach"):
        _json(_skill(rp, verb, "house-rules", "--node", "work"))
    checked = _check(rp)
    assert [s["name"] for s in checked["nodes"]["work"]] == ["house-rules"]
    assert len(_staging(rp)) == 3
    # A team attach detached and re-attached through staging comes back too.
    sh.team(rp, "schema: 1\nattach:\n  core-stage1@1:\n    review: [house-rules]\n")
    for verb in ("detach", "attach"):
        _json(_skill(rp, verb, "house-rules", "--node", "review"))
    assert [s["name"] for s in _check(rp)["nodes"]["review"]] == ["house-rules"]


def test_unreadable_manifest_is_an_error_never_an_empty_dependency_closure(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — AGENTS.md "손상·미지원 스키마를 빈 상태로 읽지 않는다" · PR 16 review: manifest.yaml이 symlink·디렉터리면 `check`·`attach`·`start` 모두 rc 2(부재만 기본 manifest)."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "base", "# base\n")
    outer = _local(rp, "outer", "# outer\n")
    real = tmp_path / "real-manifest.yaml"
    real.write_text("requires_skills: [base]\n", encoding="utf-8")
    (outer / "manifest.yaml").symlink_to(real)
    refused = _json(_skill(rp, "attach", "outer", "--node", "work"), 2)
    assert "V28" in _codes(refused["errors"]) and _staging(rp) == []
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", "attach:\n  core-stage1@1:\n    work: [outer]\n")
    assert "V28" in _codes(_check(rp, 2)["errors"])
    assert sh.refused(sh.start(rp))["refused"] == "declaration"
    (outer / "manifest.yaml").unlink()
    (outer / "manifest.yaml").mkdir()
    assert "V28" in _codes(_check(rp, 2)["errors"])


# --- PR #27 GitHub review (2026-10-28) -----------------------------------------------------


def test_a_staged_add_keeps_its_content_digest_when_skills_local_registers_the_same_path(af_bin: Path,
                                                                                       tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §3.1·§5(B M-9 `add`의 내용 digest와 다르면 `start` 거부) · PR #27 review: `skills.local.yaml`이 같은 경로를 등록해도 staged `add`의 digest 검사는 사라지지 않는다(V22)."""
    rp = sh.setup(af_bin, tmp_path)
    directory = rp.leader / "tools" / "skills" / "linting"
    directory.mkdir(parents=True)
    (directory / "SKILL.md").write_text("# lint\n", encoding="utf-8")
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
             "skills:\n  - {name: linting, source: path, path: tools/skills/linting}\n")
    _json(_skill(rp, "add", "tools/skills/linting", "--node", "work"))
    assert _check(rp)["ok"] is True
    (directory / "SKILL.md").write_text("# lint changed\n", encoding="utf-8")
    sh.commit_all(rp, "drift")
    assert "V22" in _codes(_check(rp, 2)["errors"])
    assert sh.refused(sh.start(rp))["refused"] in ("declaration", "unknown_skill")


def test_a_local_detach_of_a_dependency_only_skill_is_refused_not_silently_reattached(af_bin: Path,
                                                                                   tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources r1 §2.3 detach 규칙 (b)(남은 스킬이 요구하는 이름의 detach는 명시 거부, 조용한 재부착 없음) · PR #27 review: 직접 부착되지 않은 의존성만의 스킬을 `skills.local.yaml.detach`로 떼면 V25."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "outer", "# outer\n", manifest="requires_skills: [base]\n")
    _local(rp, "base", "# base\n")
    _json(_skill(rp, "attach", "outer", "--node", "work"))
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml",
             "detach:\n  core-stage1@1:\n    work: [base]\n")
    checked = _check(rp, 2)
    assert "V25" in _codes(checked["errors"]) and "outer" in json.dumps(checked["errors"])
    assert sh.refused(sh.start(rp))["refused"] == "skill_dependency"  # §33.9 (merge with main #30)

@pytest.mark.parametrize(("size", "form"), [(256, "inline"), (4096, "inline"), (4097, "index")])
def test_attach_and_check_preview_the_same_node_form_as_start(af_bin: Path, tmp_path: Path, size: int, form: str):
    """§32.x skill-index/T9: additive preview uses the next start's 4096-byte rule."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "preview-skill", "x" * size)
    before = _outside_staging(rp)
    preview = _json(_skill(rp, "attach", "preview-skill", "--node", "work", "--dry-run"))
    node = preview["render_preview"]["after"]["work"]
    assert node["form"] == form
    assert isinstance(node["hook_estimate_bytes"], int) and node["hook_estimate_bytes"] > 0
    assert preview["budget"]["after"]["work"] == size
    assert _staging(rp) == [] and _outside_staging(rp) == before
    _json(_skill(rp, "attach", "preview-skill", "--node", "work"))
    checked = _check(rp)
    assert checked["render_preview"]["work"] == node
    started, _ = sh.ok_start(rp)
    pinned = sh.one(rp, started["run"], "bundle.pinned")
    assert pinned.get("skills_form", {}).get("work", "inline") == form
    _abort(rp, started["run"])


def test_companion_index_floor_warns_without_blocking_and_matches_start(af_bin: Path, tmp_path: Path):
    """§33.13/T9: many companion paths exceed the hook cap; this stays a warning."""
    rp = sh.setup(af_bin, tmp_path)
    directory = _local(rp, "preview-index", "x" * 5000)
    for n in range(100):
        (directory / f"reference-{n:03d}-{'x' * 80}.md").write_text("guide\n")
    preview = _json(_skill(rp, "attach", "preview-index", "--node", "work", "--dry-run"))
    node = preview["render_preview"]["after"]["work"]
    assert node["form"] == "index" and 10000 < node["hook_estimate_bytes"] < 32000
    assert "W-HOOK" in _codes(preview["warnings"]) and preview["errors"] == []
    assert _staging(rp) == []
    _json(_skill(rp, "attach", "preview-index", "--node", "work"))
    checked = _check(rp)
    assert checked["ok"] and checked["render_preview"]["work"] == node
    assert "W-HOOK" in _codes(checked["warnings"])
    started, _ = sh.ok_start(rp)
    warning = [b for b in started["banners"] if b["code"] == "W-HOOK"]
    assert len(warning) == 1 and f"≈{node['hook_estimate_bytes']} B" in warning[0]["text"]
    _abort(rp, started["run"])


def test_review_preflight_keeps_inline_form_and_no_hook_estimate(af_bin: Path, tmp_path: Path):
    """Review has its separate channel; its size never switches it to an index."""
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, "review-preview", "x" * 6000)
    preview = _json(_skill(rp, "attach", "review-preview", "--node", "review", "--dry-run"))
    assert preview["render_preview"]["after"]["review"] == {
        "form": "inline", "hook_estimate_bytes": None,
    }
    assert "W-HOOK" not in _codes(preview["warnings"])
    assert _staging(rp) == []


def test_preflight_basis_explains_the_long_spec_gap(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, 'basis-skill', '# rules\n' + 'rule\n' * 700)
    preview = _json(_skill(rp, 'attach', 'basis-skill', '--node', 'work', '--dry-run'))
    basis = preview['hook_estimate_basis']
    assert basis == {'kind': 'lower_bound', 'spec': 'not_supplied', 'variable_suffix': 'excluded', 'full_delivery_guaranteed': False}
    assert preview['render_preview']['after']['work']['hook_estimate_bytes'] < 10000
    _json(_skill(rp, 'attach', 'basis-skill', '--node', 'work'))
    assert _check(rp)['hook_estimate_basis'] == basis
    spec = '# SPEC\n\n' + ''.join(f'- S{i}: {"w" * 700} (verify: test test_s{i})\n' for i in range(1, 9))
    started, _ = sh.ok_start(rp, '--spec', str(sh.spec_file(rp, spec)))
    assert any(b['code'] == 'W-HOOK' and 'work' in b['text'] for b in started['banners'])
    _abort(rp, started['run'])


def test_plan_hook_warning_does_not_apply_work_node_admission(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    for skill in range(4):
        name = f'large-plan-index-{skill}'
        directory = _local(rp, name, 'x' * 5000)
        for n in range(100):
            (directory / f'reference-{n:03d}-{"x" * 100}.md').write_text('guide\n')
        _json(_skill(rp, 'attach', name, '--node', 'plan'))
    preview = _check(rp)
    assert preview['render_preview']['plan']['hook_estimate_bytes'] > 32000
    assert 'W-HOOK' in _codes(preview['warnings'])
    started, _ = sh.ok_start(rp)
    assert any(b['code'] == 'W-HOOK' and 'node plan ' in b['text'] for b in started['banners'])
    assert sh.one(rp, started['run'], 'bundle.pinned')['skills_form']['plan'] == 'index'
    _abort(rp, started['run'])


def test_detach_preview_keeps_independent_before_and_after_forms(af_bin: Path, tmp_path: Path):
    rp = sh.setup(af_bin, tmp_path)
    _local(rp, 'detach-index', 'x' * 5000)
    _json(_skill(rp, 'attach', 'detach-index', '--node', 'work'))
    before_staging = _staging(rp)
    before_files = _outside_staging(rp)
    preview = _json(_skill(rp, 'detach', 'detach-index', '--node', 'work', '--dry-run'))
    before = preview['render_preview']['before']['work']
    after = preview['render_preview']['after']['work']
    assert before['form'] == 'index' and after['form'] == 'inline'
    assert before['hook_estimate_bytes'] > after['hook_estimate_bytes']
    assert _staging(rp) == before_staging and _outside_staging(rp) == before_files
