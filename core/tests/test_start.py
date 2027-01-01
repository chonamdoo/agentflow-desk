"""`af start` guards (design §6 `start`, §7.1, §5 pins; R15 r1 §2.3 선택 순서·V30·W-P1–W-P5; §20.2 PR 9).

`start` runs once per run, from the leader: it reads the declarations (team
pin, local overrides, staging) and the detection proposal once, pins the
result in the run's own ledger (`run.created`, `policy.pinned`,
`bundle.pinned`), creates the integration workspace in the central root and
the v1 claim. Every refusal happens before any write: a refused `start`
leaves no run directory, claim, binding, worktree or branch (#81).
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

PY = {"pyproject.toml": "[project]\nname = \"x\"\n"}
NEXT = {"web/package.json": "{\"dependencies\": {\"next\": \"14\"}}\n"}
GRADLE = {"build.gradle": "apply plugin: 'java'\n"}


def _team(repo, text: str) -> None:
    sh.team(repo, text)


# --- stack selection (R15 r1 §2.3) ---------------------------------------------------


def test_start_pins_stacks_once_with_selected_by_and_signals_and_never_redetects(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(R15: `start` 1회 선택이 `bundle.pinned.profile.stacks[]`로 pin되고 status·continue는 재탐지하지 않는다 — 팀 선언 시 env 진단만이 r1 추가 사유).

    원장 #238 — 유지(status·완료 판정은 start가 pin한 profile만 쓰고 fallback이 선택을 바꾸지 않는다).
    """
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, result = sh.ok_start(rp)
    run = body["run"]
    profile = sh.one(rp, run, "bundle.pinned")["profile"]
    [stack] = profile["stacks"]
    assert stack["id"] == "default" and stack["profile"] == "python" and stack["root"] == "."
    assert stack["selected_by"] == "auto"
    assert stack["signals"] == ["pyproject.toml:pyproject.toml"]
    catalog = ih.run(rp.binary, "decl", "profile", "python", cwd=rp.leader, home=rp.home)
    assert stack["digest"] == json.loads(catalog.stdout)["digest"]
    assert profile["detect_rules_digest"] == json.loads(
        sh.af(rp, "stack", "detect", "--json").stdout)["detect_rules_digest"]
    assert [b["code"] for b in body["banners"]].count("W-P1") == 1
    pinned = sh.ledger_path(rp, run).read_bytes()

    # A new manifest after start (the agent adds a stack): the pin is unchanged.
    sh.write(sh.ws_of(body) / "web" / "package.json", "{\"dependencies\": {\"next\": \"14\"}}\n")
    sh.write(rp.leader / "web" / "package.json", "{\"dependencies\": {\"next\": \"14\"}}\n")
    status = sh.af(rp, "status", "--run", run)
    assert status.returncode == 0, status.stderr
    row = {r["run"]: r for r in sh.report(status)["runs"]}[run]
    assert row["stacks"] == [{"id": "default", "profile": "python", "root": ".", "selected_by": "auto"}]
    assert sh.ledger_path(rp, run).read_bytes() == pinned
    sh.af(rp, "continue", "--run", run, cwd=sh.ws_of(body))
    assert len(sh.of_type(rp, run, "bundle.pinned")) == 1
    assert sh.one(rp, run, "bundle.pinned")["profile"] == profile


def test_start_selection_order_without_team_is_env_explicit_staging_local_auto_fallback(af_bin: Path,
                                                                                         tmp_path: Path):
    """원장 #236 — 변경(팀 선언이 없으면 env → `--profile` → staging → `stacks.local.yaml` → auto(exact만) → generic fallback; R15 D-P1)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)

    def pinned(*args, env=None):
        body, _ = sh.ok_start(rp, *args, extra_env=env)
        [stack] = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
        sh.af(rp, "abort", "--run", body["run"])
        return stack

    env_stack = pinned(env={"AGENT_FLOW_PROFILE": "node"})
    assert (env_stack["profile"], env_stack["selected_by"]) == ("node", "env")
    explicit = pinned("--profile", "typescript")
    assert (explicit["profile"], explicit["selected_by"]) == ("typescript", "explicit")
    sh.write(rp.leader / ".agent-flow" / "stacks.local.yaml",
             "stacks:\n  - {id: default, profile: generic, root: .}\n")
    local = pinned()
    assert (local["profile"], local["selected_by"]) == ("generic", "local")
    (rp.leader / ".agent-flow" / "stacks.local.yaml").unlink()
    auto = pinned()
    assert (auto["profile"], auto["selected_by"]) == ("python", "auto")
    (rp.leader / "pyproject.toml").unlink()
    sh.commit_all(rp, "rm")
    fallback = pinned()
    assert (fallback["profile"], fallback["selected_by"]) == ("generic", "fallback")


def test_team_declaration_makes_env_diagnostic_only_and_ignores_unlisted_overrides(af_bin: Path, tmp_path: Path):
    """원장 #236 — 변경(팀 선언(`team.yaml.stacks[]`)이 있으면 env `AGENT_FLOW_PROFILE`은 진단(W-P5)이고 `policy_envelope.stacks.allow_override`에 없는 override는 무시 + `ignored_overrides[]`; R15 A#7)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _team(rp, "schema: 1\nprofile: generic\n")
    sh.write(rp.leader / ".agent-flow" / "stacks.local.yaml", "stacks:\n  - {id: default, profile: node, root: .}\n")
    body, _ = sh.ok_start(rp, "--profile", "typescript", extra_env={"AGENT_FLOW_PROFILE": "python"})
    [stack] = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert (stack["profile"], stack["selected_by"]) == ("generic", "team")
    assert stack["overrides_team"] is False
    assert sorted(stack["ignored_overrides"]) == ["env", "explicit", "local"]
    assert [b["code"] for b in body["banners"]].count("W-P5") == 1
    sh.af(rp, "abort", "--run", body["run"])

    # An allowed kind of override applies and is marked.
    _team(rp, "schema: 1\nprofile: generic\npolicy_envelope:\n  stacks:\n    allow_override: [local]\n")
    body, _ = sh.ok_start(rp, extra_env={"AGENT_FLOW_PROFILE": "python"})
    [stack] = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert (stack["profile"], stack["overrides_team"]) == ("node", True)
    assert stack["ignored_overrides"] == ["env"]

def test_multi_stack_pin_lifts_the_stage1_single_stack_refusal(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-stack-verify`(R15 K-P9 1a 거부 해제): 최종 `stacks[]` ≥ 2도 pin한다 — `auto` exact 후보 여럿은 `af stack confirm --from-detect`와 같은 root 유도 id(`root`·`svc`), 팀 선언 2개는 선언 id 그대로; 스택마다 profile 사본이 bundle에 있다."""
    rp = sh.setup(af_bin, tmp_path, files={**PY, "svc/pyproject.toml": PY["pyproject.toml"]})
    body, _ = sh.ok_start(rp)
    stacks = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert [(s["id"], s["profile"], s["root"], s["selected_by"]) for s in stacks] == [
        ("root", "python", ".", "auto"), ("svc", "python", "svc", "auto")]
    assert [s["id"] for s in body["stacks"]] == ["root", "svc"]
    bundle = lf.run_dir(rp.common, body["run"]) / "bundle"
    assert (bundle / "profile.root.json").is_file() and (bundle / "profile.svc.json").is_file()
    sh.af(rp, "abort", "--run", body["run"])
    _team(rp, "schema: 1\nstacks:\n  - {id: api, profile: python, root: .}\n  - {id: web, profile: python, root: svc}\n")
    body, _ = sh.ok_start(rp)
    stacks = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    assert [(s["id"], s["root"], s["selected_by"]) for s in stacks] == [("api", ".", "team"), ("web", "svc", "team")]


def test_generic_fallback_records_reason_and_zero_required_gates_is_a_banner(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·R15 K-P6: fallback은 `selected_by: fallback` + 사유, 필수 gate 0은 W-P3 배너(`require_gates_reason` 구분), 팀 `refuse`면 rc 2."""
    rp = sh.setup(af_bin, tmp_path)
    body, _ = sh.ok_start(rp)
    pin = sh.one(rp, body["run"], "bundle.pinned")["profile"]
    assert pin["stacks"][0]["selected_by"] == "fallback"
    assert pin["policy"]["require_gates_reason"] == "unsupported_stack"
    assert "W-P3" in [b["code"] for b in body["banners"]]
    sh.af(rp, "abort", "--run", body["run"])
    _team(rp, "schema: 1\nprofile: generic\npolicy_envelope:\n  require_gates: refuse\n")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "require_gates"
    assert sh.residue(rp) == before


def test_pin_diagnostics_never_change_the_decision_or_the_effective_stacks_digest(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 v2.10 medium 8: 두 clone의 `effective_digest`(선언 투영)는 같고, 진단 provenance(`selected_by`·`ignored_overrides`·`signals`·`disagreement`)는 달라도 Decision이 같다."""
    team = "schema: 1\nprofile: python\n"
    a = sh.setup(af_bin, tmp_path / "a", files={**PY, ".agent-flow/team.yaml": team})
    b = sh.setup(af_bin, tmp_path / "b", files={**PY, ".agent-flow/team.yaml": team, **NEXT})
    body_a, _ = sh.ok_start(a)
    body_b, _ = sh.ok_start(b, extra_env={"AGENT_FLOW_PROFILE": "node"})
    pin_a = sh.one(a, body_a["run"], "bundle.pinned")["profile"]
    pin_b = sh.one(b, body_b["run"], "bundle.pinned")["profile"]
    assert pin_a["effective_digest"] == pin_b["effective_digest"]
    assert pin_a["stacks"][0]["ignored_overrides"] != pin_b["stacks"][0]["ignored_overrides"]
    assert pin_b["stacks"][0]["disagreement"] is not None
    projection = {"stacks": [{k: s[k] for k in ("id", "profile", "digest", "root", "provision_root",
                                                 "depends_on", "gates_always")} for s in pin_a["stacks"]],
                  "policy": pin_a["policy"]}
    assert pin_a["effective_digest"] == hashlib.sha256(lf.canonical(projection)).hexdigest()

    # Rewriting only the provenance fields keeps the Decision (replay of both).
    records = sh.records(a, body_a["run"])
    altered = []
    for r in records:
        r = {k: v for k, v in r.items() if k not in ("seq", "prev_hash", "hash", "run")}
        if r["type"] == "bundle.pinned":
            for s in r["payload"]["profile"]["stacks"]:
                s.update(selected_by="env", ignored_overrides=["explicit"], signals=["x:y"],
                         disagreement={"unpinned": ["web"], "missing_signals": []})
        altered.append(r)
    other = lf.run_id(77)
    lf.write_run(a.common, other, altered)
    replay = lambda run: json.loads(sh.af(a, "replay", "--run", run).stdout)["final"]  # noqa: E731
    assert replay(other) == replay(body_a["run"])


# --- pins of run.created (G-P2·G-P13) ---------------------------------------------------------


def test_start_resolves_model_aliases_to_full_names_and_pins_them(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `run.created.providers[]`·product-gaps G-P2: alias는 전체 모델 이름으로 resolve해 pin, 모르는 이름과 `--model reviewer=`는 rc 2·잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp, "--model", "worker=opus")
    created = sh.one(rp, body["run"], "run.created")
    assert created["providers"] == [{"role": "worker", "model": "claude-opus-5-5"}]
    assert created["kit_version"] == ih.kit_json(rp.leader)["kit"]["version"]
    body2, _ = sh.ok_start(rp, "--model", "worker=claude-sonnet-5-5")
    created2 = sh.one(rp, body2["run"], "run.created")
    assert created2["providers"] == [{"role": "worker", "model": "claude-sonnet-5-5"}]
    before = sh.residue(rp)
    for bad in ("worker=opux", "reviewer=", "reviewer=opus", "reviewer=opux"):
        refused = sh.refused(sh.start(rp, "--model", bad))
        assert refused["refused"] == "unknown_model", (bad, refused)
        if bad.startswith("reviewer="):
            assert "execution.reviewers" in refused["message"], refused
        assert sh.residue(rp) == before


def test_start_pins_kit_version_render_format_and_digests(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §5·§15 G-P13: `run.created{kit_version, render_format, pricing_digest, prompt_protocol_digest, security_digest, target_ref}` pin."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    created = sh.one(rp, body["run"], "run.created")
    pricing = ih.kit_json(rp.leader)["asset_pins"]["pricing.json"]
    assert created["pricing_digest"] == pricing
    assert len(created["prompt_protocol_digest"]) == 64 and len(created["security_digest"]) == 64
    assert created["target_ref"] == "refs/heads/main"
    assert created["enforcement"] == "none"
    assert created["host_compat"]["host"] == "claude" and created["host_compat"]["registered"] is True
    assert "W-ENF" in [b["code"] for b in body["banners"]]


# --- spec baseline (#162·high 1) --------------------------------------------------------------

def test_start_refuses_secret_shaped_baseline_items_and_leaves_no_residue(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(start 실패는 잔류 0) — 설계 §5·§13(d) v2.10 high 1: baseline 항목의 비밀 모양 문자열은 append 전에 rc 2, 필드 경로만 출력(원문·마스킹본 0)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    token = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
    spec = sh.write(tmp_path / "spec.md", f"- S1: call the API with {token} (verify: manual)\n")
    before = sh.residue(rp)
    result = sh.start(rp, "--spec", str(spec))
    body = sh.refused(result)
    assert body["refused"] == "secret_shaped"
    assert "items[0].requirement" in body["message"]
    assert token not in result.stdout + result.stderr
    assert sh.residue(rp) == before


def test_malformed_spec_items_are_refused_before_any_write(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(start 실패는 잔류 0) — 설계 §4.1: criterion마다 verifier 1개, 형식이 아닌 항목 줄은 기본값이 아니라 rc 2."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    for text in ("- S1: no verifier here\n", "- S1: a (verify: test x)\n- S1: b (verify: manual)\n",
                 "- S1: c (verify: oracle x)\n", "# empty\n"):
        spec = sh.write(tmp_path / "spec.md", text)
        assert sh.refused(sh.start(rp, "--spec", str(spec)))["refused"] == "spec_invalid", text
    assert sh.residue(rp) == before


# --- composition and the team pin -------------------------------------------------------------


def test_start_requires_a_composition_unless_the_team_pins_one(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `start`·§10.6: `enabled.default = null`인 동안 `--composition` 필수(없으면 목록 + rc 2), `team.yaml.composition`은 명시 선택(`selected_by: team_pin`)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body = sh.refused(sh.start(rp, composition=None))
    assert body["refused"] == "composition_required" and "core-stage1" in body["available"]
    assert sh.refused(sh.start(rp, composition="nope"))["refused"] == "unknown_composition"
    _team(rp, "schema: 1\ncomposition: {id: core-stage1, version: 1}\n")
    started, _ = sh.ok_start(rp, composition=None)
    graph = sh.one(rp, started["run"], "bundle.pinned")["graph"]
    assert (graph["id"], graph["version"], graph["selected_by"]) == ("core-stage1", 1, "team_pin")
    team = sh.one(rp, started["run"], "bundle.pinned")["team"]
    assert team["path"] == ".agent-flow/team.yaml"
    assert team["digest"] == hashlib.sha256((rp.leader / ".agent-flow/team.yaml").read_bytes()).hexdigest()


TEAM_PIN = "schema: 1\ncomposition: {id: core-stage1, version: 1}\n"
CUSTOM_PIN = "schema: 1\ncomposition: {path: .agent-flow/compositions/ours.yaml, blob_digest: " + "a" * 64 + "}\n"


@pytest.mark.parametrize("pin,pinned", ((TEAM_PIN, "core-stage1@1"), (CUSTOM_PIN, ".agent-flow/compositions/ours.yaml")),
                         ids=("id_pin", "path_pin"))
@pytest.mark.parametrize("wanted,resolved", (("bugfix@1", "bugfix@1"), ("bugfix", "bugfix@1"),
                                             ("figure-out@1", "figure-out@1")))
def test_an_explicit_composition_other_than_the_team_pin_is_refused(af_bin: Path, tmp_path: Path, pin, pinned,
                                                                    wanted, resolved):
    """원장 해당 없음 — 설계 §6 `start`(팀 pin 파일 1회 읽기, composition 불일치는 rc 2)·제안 work-type-router §1·§10(팀 pin이
    이긴다): 팀 pin이 있으면 그와 다른 `--composition`은 조용히 pin을 덮지 않고 rc 2 `composition_conflicts_team_pin`이다.
    본문은 pin과 (해석된) 요청을 함께 말하고 잔류 0이다. `{path, blob_digest}` pin에도 kit 그래프는 다르다(`--route`의
    `route_conflicts_team_pin`과 같은 비교)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _team(rp, pin)
    before = sh.residue(rp)
    body = sh.refused(sh.start(rp, composition=wanted))
    assert body["refused"] == "composition_conflicts_team_pin", body
    assert pinned in body["message"] and resolved in body["message"], body
    if pin == CUSTOM_PIN:
        # `start` does not run a path-pinned team graph, so the refusal must name the way out
        # (change or remove the pin) instead of a --composition that can never match.
        assert "path-pinned" in body["message"] and "team.yaml" in body["message"], body
    assert sh.residue(rp) == before


@pytest.mark.parametrize("wanted", ("core-stage1@1", "core-stage1"))
def test_an_explicit_composition_equal_to_the_team_pin_starts_as_an_explicit_choice(af_bin: Path, tmp_path: Path,
                                                                                    wanted):
    """원장 해당 없음 — 설계 §6 `start`·제안 work-type-router §10 3: 팀 pin과 같은 `--composition`(버전 생략은 kit에서 해석한
    `id@version`으로 비교)은 시작되고 `selected_by`는 지금처럼 `explicit`이다 — 선택 출처는 사용자가 준 인자이고 pin은 그것을
    제한할 뿐이다(`--route`가 pin과 같으면 `team_pin`이 아니라 `agent`인 것과 같은 규칙). 회귀 guard — 기준 커밋에서도 통과한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _team(rp, TEAM_PIN)
    body, _ = sh.ok_start(rp, composition=wanted)
    graph = sh.one(rp, body["run"], "bundle.pinned")["graph"]
    assert (graph["id"], graph["version"], graph["selected_by"]) == ("core-stage1", 1, "explicit")
    assert body["composition"] == {"id": "core-stage1", "version": 1, "selected_by": "explicit"}


@pytest.mark.parametrize("wanted", ("parallel@1", "orchestrate@1", "orchestrate"))
def test_an_opt_in_composition_against_a_team_pin_is_refused(af_bin: Path, tmp_path: Path, wanted):
    """원장 해당 없음 — 설계 §6 `start`(composition 불일치는 rc 2)·제안 parallel-fanout §8·orchestrate-mode §9 결정 1(opt-in
    그래프는 팀 pin이 될 수 없다): 팀 pin이 있으면 opt-in 그래프의 명시 선택도 `--managed` 여부와 무관하게 rc 2
    `composition_conflicts_team_pin`이고 잔류 0이다 — pin 거부가 `managed_required`보다 먼저다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _team(rp, TEAM_PIN)
    before = sh.residue(rp)
    for extra in (("--managed",), ()):
        body = sh.refused(sh.start(rp, *extra, composition=wanted))
        assert body["refused"] == "composition_conflicts_team_pin", (extra, body)
        assert "core-stage1@1" in body["message"] and wanted.split("@")[0] + "@1" in body["message"], body
        assert sh.residue(rp) == before


def test_without_a_team_pin_every_explicit_composition_starts_as_before(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `start`·§10.6: 팀 pin이 없으면 지금 경로는 그대로다 — kit 그래프와 opt-in 그래프(`--managed`)의
    명시 선택은 `selected_by: explicit`로 시작되고, opt-in은 `--managed` 없이 `managed_required`다. 회귀 guard — 기준 커밋에서도
    통과한다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    for wanted, graph_id in (("core-stage1@1", "core-stage1"), ("core-stage1", "core-stage1"),
                             ("bugfix@1", "bugfix"), ("refactor@1", "refactor"), ("figure-out@1", "figure-out"),
                             ("parallel@1", "parallel"), ("orchestrate", "orchestrate")):
        extra = ("--managed",) if graph_id in ("parallel", "orchestrate") else ()
        if extra:
            before = sh.residue(rp)
            assert sh.refused(sh.start(rp, composition=wanted))["refused"] == "managed_required"
            assert sh.residue(rp) == before
        body, _ = sh.ok_start(rp, *extra, composition=wanted)
        graph = sh.one(rp, body["run"], "bundle.pinned")["graph"]
        assert (graph["id"], graph["version"], graph["selected_by"]) == (graph_id, 1, "explicit"), wanted
        sh.af(rp, "abort", "--run", body["run"])


def test_team_kit_min_version_above_the_running_kit_is_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `start`·§16: `kit.min_version` 미달은 rc 2, 잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    _team(rp, "schema: 1\nkit: {min_version: 99.0.0, pin: compatible}\n")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "kit_too_old"
    assert sh.residue(rp) == before


def test_malformed_declarations_stop_start_with_their_path_and_line(af_bin: Path, tmp_path: Path):
    """원장 #81 — 유지(잔류 0) — 설계 G-P15: 손상 선언 파일(team·local·staging)은 빈 상태가 아니라 rc 2 + 경로·줄."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    _team(rp, "schema: 1\nprofil: python\n")
    body = sh.refused(sh.start(rp))
    assert body["refused"] == "declaration" and "team.yaml:2" in body["message"]
    (rp.leader / ".agent-flow" / "team.yaml").unlink()
    sh.commit_all(rp, "drop the team pin")
    before = sh.residue(rp)
    staging = rp.common / "agent-flow" / "stacks-staging.json"
    staging.write_text("{not json", encoding="utf-8")
    assert sh.refused(sh.start(rp))["refused"] == "declaration"
    staging.unlink()
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", "attach:\n  core-stage1@1:\n    work: [Bad_Name]\n")
    assert sh.refused(sh.start(rp))["refused"] == "declaration"
    assert sh.residue(rp) == before


def test_attached_kit_skill_is_pinned_in_the_bundle_overlay(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 (6) R14: `team.yaml ∪ skills.local.yaml ∪ staging` overlay는 자기 bundle에만 pin(leader 무쓰기), 모르는 이름은 rc 2."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", "attach:\n  core-stage1@1:\n    work: [agent-flow]\n")
    leader_before = ih.tree_state(rp.leader / ".agent-flow", skip=("runs", "bindings", "cache"))
    body, _ = sh.ok_start(rp)
    bundle = sh.one(rp, body["run"], "bundle.pinned")
    skill = bundle["skills"]["agent-flow"]
    assert skill["tier"] == "kit" and len(skill["sha256"]) == 64
    assert bundle["skills_placements"]["work"][0][:2] == ["agent-flow", skill["sha256"]]
    assert bundle["graph"]["eval_status"]["custom"]["cause"] == "attach_overlay"
    assert ih.tree_state(rp.leader / ".agent-flow", skip=("runs", "bindings", "cache")) == leader_before
    sh.af(rp, "abort", "--run", body["run"])
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", "attach:\n  core-stage1@1:\n    work: [no-such-skill]\n")
    assert sh.refused(sh.start(rp))["refused"] == "unknown_skill"


# --- repository refusals (§7.1 (2)) --------------------------------------------------------


@pytest.mark.parametrize("config", (["extensions.worktreeConfig", "true"], ["core.logAllRefUpdates", "false"],
                                    ["core.fsmonitor", "/tmp/x"], ["core.hooksPath", "hooks2"],
                                    ["filter.local.clean", "cat"], ["filter.local.smudge", "cat"]))
def test_repositories_the_run_cannot_observe_are_refused(af_bin: Path, tmp_path: Path, config):
    """원장 해당 없음 — 설계 §7.1 (2): `extensions.worktreeConfig`·`core.logAllRefUpdates=false`·실행 파일을 지정하는 repo config(`policy.repo_config_executables: refuse`)는 rc 2, 잔류 0."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    rp.git("config", *config)
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "repository"
    assert sh.residue(rp) == before


def test_shallow_repository_is_refused(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1 (2): shallow 저장소는 `--is-ancestor` 증명 불가라 rc 2."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    (rp.common / "shallow").write_text(rp.git("rev-parse", "HEAD") + "\n", encoding="utf-8")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "repository"
    assert sh.residue(rp) == before


def test_dirty_leader_needs_allow_dirty(af_bin: Path, tmp_path: Path):
    """원장 #136 — 유지(명시 attach·시작은 dirty leader를 거부) — 설계 §7.1: dirty leader는 `--allow-dirty` 명시 시에만."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    (rp.leader / "README.md").write_text("edited\n", encoding="utf-8")
    before = sh.residue(rp)
    assert sh.refused(sh.start(rp))["refused"] == "dirty_leader"
    assert sh.residue(rp) == before
    sh.ok_start(rp, "--allow-dirty")


def test_start_records_the_leader_baseline_observation(af_bin: Path, tmp_path: Path):
    """원장 #165 — 유지(leader 변화는 세 축으로 분류 — 기준선은 start가 기록) — 설계 §7.2: `leader.observed` 기준선 1건(HEAD·status·보안 digest)."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    body, _ = sh.ok_start(rp)
    [observed] = [r["payload"] for r in sh.of_type(rp, body["run"], "leader.observed")]
    head = rp.git("rev-parse", "HEAD")
    assert observed["head"] == {"old": head, "new": head, "branch": "refs/heads/main"}
    assert observed["status_paths"] == []
    assert observed["security_digest"] == sh.one(rp, body["run"], "run.created")["security_digest"]


def test_stage1_graph_is_the_only_loadable_composition(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(run은 kit이 pin한 정의로만) — 설계 §10.5 V19·§10.6(§10 그래프 1단계 guard): 1단계 bundle은 내장 `core-stage1`만 싣는다 — 저장소의 `.agent-flow/compositions/`에 둔 다른 그래프(`mine`)는 `start`가 `unknown_composition`으로 거부(잔류 0)하고, 같은 id의 저장소 사본을 고쳐 두어도 pin되는 그래프는 kit 내장본(골든 `digest_expanded`)이다."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    shipped = (Path(__file__).resolve().parent.parent / "assets" / "compositions" / "core-stage1" / "1.yaml")
    text = shipped.read_text("utf-8")
    sh.write(rp.leader / ".agent-flow" / "compositions" / "mine" / "1.yaml", text.replace("id: core-stage1", "id: mine"))
    sh.write(rp.leader / ".agent-flow" / "compositions" / "core-stage1" / "1.yaml",
             text.replace("description: stage-1 run", "description: an edited copy"))
    sh.commit_all(rp, "repository compositions")
    before = sh.residue(rp)
    refused = sh.refused(sh.start(rp, composition="mine"))
    assert refused["refused"] == "unknown_composition" and refused["available"] == ["bugfix", "core-stage1", "figure-out", "refactor"], refused
    assert sh.residue(rp) == before
    body, _ = sh.ok_start(rp)
    graph = sh.one(rp, body["run"], "bundle.pinned")["graph"]
    assert (graph["id"], graph["version"]) == ("core-stage1", 1)
    assert graph["digest_expanded"] == lf.CORE_STAGE1_EXPANDED, graph


def test_managed_full_model_pin_does_not_relax_stage_one_alias_validation(af_bin: Path, tmp_path: Path):
    """Explicit managed provider/model pin is separate from the price catalogue."""
    rp = sh.setup(af_bin, tmp_path, files=PY)
    before = sh.residue(rp)
    cases = [([], "worker=codex:gpt-6.1-sol"),
             (["--managed"], "worker=gpt-6.1-sol"),
             (["--managed"], "worker=codex:sonnet"),
             (["--managed"], "worker=claude:opus"),
             (["--managed"], "worker=claude:fable"),
             (["--managed"], "reviewer=codex:gpt-6.1-sol")]
    for flags, model in cases:
        assert sh.refused(sh.start(rp, *flags, "--model", model))["refused"] == "unknown_model"
        assert sh.residue(rp) == before
    body, _ = sh.ok_start(rp, "--managed", "--model", "worker=codex:gpt-6.1-sol")
    created = sh.one(rp, body["run"], "run.created")
    assert created["managed_worker"] is True
    assert created["providers"] == [{"role": "worker", "model": "codex:gpt-6.1-sol"}]
